//! PostGIS rasters: a table's `raster` column, its tiles put together into one raster.
//!
//! A table of tiles (as `raster2pgsql` loads one, and QGIS's `postgresraster` provider reads it)
//! is read whole, at the finest of its resolutions that fits the samples a raster may hold: the
//! table's own, else one of its overview tables (`raster_overviews`, `raster2pgsql -l`), else
//! the coarsest of them read at a step. What a server sends is hostile input: each tile's bytes
//! are checked against the size its header gives before a pixel is read.

use super::{Conn, PROBE_TIMEOUT, ident};
use crate::raster::{ColorHint, Crs, GeoTransform, Raster};
use crate::{DataError, Result};
use postgres::types::Type;

/// A table's raster column, as `raster_columns` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterTable {
    pub schema: String,
    pub name: String,
    pub column: String,
    /// The SRID its constraints give (0 when it has none).
    pub srid: i32,
}

impl RasterTable {
    /// Its name: with its schema unless that is `public`.
    pub fn label(&self) -> String {
        if self.schema == "public" { self.name.clone() } else { format!("{}.{}", self.schema, self.name) }
    }

    /// Whether `name` (`table`, `schema.table`, either with `:column`, any case) names it.
    pub fn is_named(&self, name: &str) -> bool {
        let (table, column) = match name.rsplit_once(':') {
            Some((t, c)) => (t, Some(c)),
            None => (name, None),
        };
        let full = format!("{}.{}", self.schema, self.name);
        (table.eq_ignore_ascii_case(&self.name) || table.eq_ignore_ascii_case(&full))
            && column.is_none_or(|c| c.eq_ignore_ascii_case(&self.column))
    }

    /// Its name with `:column`, which names it among several raster columns of its table.
    pub fn label_with_column(&self) -> String {
        format!("{}:{}", self.label(), self.column)
    }

    fn sql_from(&self) -> String {
        format!("{}.{}", ident(&self.schema), ident(&self.name))
    }
}

/// The raster columns of the database: none when it has no PostGIS raster support.
pub fn raster_tables(conn: &Conn) -> Result<Vec<RasterTable>> {
    const SQL: &str =
        "SELECT r_table_schema::text, r_table_name::text, r_raster_column::text, COALESCE(srid, 0) FROM raster_columns ORDER BY 1, 2, 3";
    // A database without `postgis_raster` has no such view: no raster tables.
    let exists: bool =
        conn.with(|c| c.query_typed_one("SELECT to_regclass('raster_columns') IS NOT NULL", &[]))?.try_get(0).unwrap_or(false);
    if !exists {
        return Ok(Vec::new());
    }
    let rows = conn.with(|c| c.query_typed(SQL, &[]))?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some(RasterTable { schema: r.try_get(0).ok()?, name: r.try_get(1).ok()?, column: r.try_get(2).ok()?, srid: r.try_get(3).ok()? })
        })
        .collect())
}

/// The raster column `name` names (`table`, `schema.table`, with `:column` for one of several),
/// if it names one; an error when it names several.
pub fn find_raster_table(conn: &Conn, name: &str) -> Result<Option<RasterTable>> {
    let found: Vec<RasterTable> = raster_tables(conn)?.into_iter().filter(|t| t.is_named(name)).collect();
    match found.len() {
        0 | 1 => Ok(found.into_iter().next()),
        _ => Err(DataError::Format(format!("{name}: names several raster columns; add it as table:column"))),
    }
}

/// One resolution the raster can be read at: its own table, or an overview table, with the size
/// of its cells.
#[derive(Clone, Debug)]
struct Level {
    from: String,
    column: String,
    /// The size of a cell, across and down (both positive).
    cell: (f64, f64),
}

/// The tiles' common extent, `(min_x, min_y, max_x, max_y)`, in the table's coordinates.
type Bounds = (f64, f64, f64, f64);

/// Reads the raster `t` holds, put together from its tiles, holding at most `max_samples`
/// samples (cells × bands): at its own resolution, or its finest overview that fits, else the
/// coarsest read every few cells. `overview` says the size of the whole raster when it was read
/// at a coarser one.
pub fn read(conn: &Conn, t: &RasterTable, max_samples: usize) -> Result<Raster> {
    let from = t.sql_from();
    let col = ident(&t.column);
    let label = t.label();
    let no_tiles = || DataError::Format(format!("{label}: the raster table has no tiles"));
    // The tiles' extent, and that none is turned (a skewed grid isn't one raster).
    let sql = format!(
        "SELECT ST_XMin(e), ST_YMin(e), ST_XMax(e), ST_YMax(e), skewed, srid, bands FROM (SELECT ST_Extent(ST_Envelope({col})) AS e, \
         bool_or(ST_SkewX({col}) <> 0 OR ST_SkewY({col}) <> 0) AS skewed, min(ST_SRID({col})) AS srid, max(ST_NumBands({col})) AS bands \
         FROM {from} WHERE {col} IS NOT NULL) s WHERE e IS NOT NULL"
    );
    let row = conn.snapshot(None, |c| c.query_typed_opt(sql.as_str(), &[]))?.ok_or_else(no_tiles)?;
    let bounds: Bounds = (
        row.try_get(0).map_err(super::err)?,
        row.try_get(1).map_err(super::err)?,
        row.try_get(2).map_err(super::err)?,
        row.try_get(3).map_err(super::err)?,
    );
    if row.try_get::<_, Option<bool>>(4).ok().flatten() == Some(true) {
        return Err(DataError::Format(format!("{label}: its tiles are turned (skewed), which RustGIS doesn't read")));
    }
    let srid: i32 = row.try_get::<_, Option<i32>>(5).ok().flatten().unwrap_or(t.srid);
    let bands = row.try_get::<_, Option<i32>>(6).ok().flatten().filter(|b| *b > 0).ok_or_else(no_tiles)? as usize;
    let crs = u32::try_from(srid)
        .ok()
        .filter(|s| *s != 0)
        .map(|s| Crs::from_epsg(s).ok_or_else(|| DataError::Format(format!("{label}: EPSG:{s} isn't a coordinate system RustGIS knows"))))
        .transpose()?;

    // Its own resolution, then its overviews' from the finest.
    let mut levels = vec![level(conn, from.clone(), t.column.clone())?.ok_or_else(no_tiles)?];
    const OVERVIEWS: &str = "SELECT o_table_schema::text, o_table_name::text, o_raster_column::text FROM raster_overviews \
                             WHERE r_table_schema = $1 AND r_table_name = $2 AND r_raster_column = $3 ORDER BY overview_factor";
    let has_overviews: bool =
        conn.with(|c| c.query_typed_one("SELECT to_regclass('raster_overviews') IS NOT NULL", &[]))?.try_get(0).unwrap_or(false);
    if has_overviews {
        let params: [(&(dyn postgres::types::ToSql + Sync), Type); 3] =
            [(&t.schema, Type::TEXT), (&t.name, Type::TEXT), (&t.column, Type::TEXT)];
        for r in conn.with(|c| c.query_typed(OVERVIEWS, &params))? {
            let (Ok(schema), Ok(name), Ok(column)) = (r.try_get::<_, String>(0), r.try_get::<_, String>(1), r.try_get::<_, String>(2))
            else {
                continue;
            };
            if let Some(l) = level(conn, format!("{}.{}", ident(&schema), ident(&name)), column)? {
                levels.push(l);
            }
        }
    }
    let size = |cell: (f64, f64)| grid_size(bounds, cell);
    let whole = size(levels[0].cell);
    let fits = |l: &Level| size(l.cell).is_some_and(|(w, h)| (w as usize).saturating_mul(h as usize).saturating_mul(bands) <= max_samples);
    let (chosen, step) = match levels.iter().find(|l| fits(l)) {
        Some(l) => (l.clone(), 1usize),
        None => {
            // The coarsest, every `step`-th cell across and down.
            let l = levels.iter().max_by(|a, b| a.cell.0.total_cmp(&b.cell.0)).cloned().ok_or_else(no_tiles)?;
            let (w, h) = size(l.cell).ok_or_else(|| DataError::Format(format!("{label}: raster too large")))?;
            let n = (w as f64) * (h as f64) * bands as f64;
            (l, (n / max_samples.max(1) as f64).sqrt().ceil().max(1.0) as usize)
        }
    };
    let cell = (chosen.cell.0 * step as f64, chosen.cell.1 * step as f64);
    let (w, h) = size(cell).ok_or_else(|| DataError::Format(format!("{label}: raster too large")))?;
    let n = (w as usize).checked_mul(h as usize).ok_or_else(|| DataError::Format(format!("{label}: raster too large")))?;

    let sql = format!("SELECT {}::bytea FROM {} WHERE {} IS NOT NULL", ident(&chosen.column), chosen.from, ident(&chosen.column));
    let rows = conn.snapshot(None, |c| c.query_typed(sql.as_str(), &[]))?;
    let mut mosaic = Mosaic { bounds, cell, width: w, height: h, data: Vec::new(), nodata: None, pixel: None };
    for r in &rows {
        let bytes: &[u8] = r.try_get(0).map_err(super::err)?;
        let tile = Tile::parse(bytes).map_err(|e| DataError::Format(format!("{label}: {e}")))?;
        mosaic.place(&tile, bands, n)?;
    }
    let Mosaic { data, nodata, pixel, .. } = mosaic;
    if data.is_empty() {
        return Err(no_tiles());
    }
    let pixel = pixel.unwrap_or(PixelType::F32);
    let color = match (bands, pixel) {
        (3, PixelType::U8) => ColorHint::Rgb { alpha: false },
        (4, PixelType::U8) => ColorHint::Rgb { alpha: true },
        _ => ColorHint::Gray,
    };
    let transform = GeoTransform { origin_x: bounds.0, origin_y: bounds.3, pixel_width: cell.0, pixel_height: -cell.1 };
    let mut out = Raster::new(label.clone(), w, h, data, transform, crs.unwrap_or(Crs::LonLat), nodata, color, pixel.name())?;
    out.crs_assumed = crs.is_none();
    out.source = Some(label);
    if (w, h) != whole.unwrap_or((w, h)) {
        out.overview = whole;
    }
    Ok(out)
}

/// The resolution a table of tiles is at, from one of its tiles: `None` for a table with none.
fn level(conn: &Conn, from: String, column: String) -> Result<Option<Level>> {
    let col = ident(&column);
    let sql = format!("SELECT abs(ST_ScaleX({col})), abs(ST_ScaleY({col})) FROM {from} WHERE {col} IS NOT NULL LIMIT 1");
    let row = conn.snapshot(Some(PROBE_TIMEOUT), |c| c.query_typed_opt(sql.as_str(), &[]))?;
    Ok(row.and_then(|r| {
        let cell: (f64, f64) = (r.try_get(0).ok()?, r.try_get(1).ok()?);
        (cell.0 > 0.0 && cell.1 > 0.0 && cell.0.is_finite() && cell.1.is_finite()).then_some(Level { from, column, cell })
    }))
}

/// The cells across and down `bounds` at cells of `cell`, when they fit a raster's sides.
fn grid_size(b: Bounds, cell: (f64, f64)) -> Option<(u32, u32)> {
    // A side a hair past a whole number of cells (the extent's rounding) isn't a cell more.
    let side = |len: f64, c: f64| {
        let n = len / c;
        let n = if (n - n.round()).abs() < 1e-6 { n.round() } else { n.ceil() };
        (n.is_finite() && n >= 1.0 && n <= f64::from(u32::MAX)).then_some(n as u32)
    };
    Some((side(b.2 - b.0, cell.0)?, side(b.3 - b.1, cell.1)?))
}

/// A band's pixel type, as PostGIS numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PixelType {
    /// 1, 2 and 4-bit and 8-bit unsigned: one byte a pixel.
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl PixelType {
    fn from_code(code: u8) -> Option<PixelType> {
        Some(match code {
            0..=2 | 4 => PixelType::U8,
            3 => PixelType::I8,
            5 => PixelType::I16,
            6 => PixelType::U16,
            7 => PixelType::I32,
            8 => PixelType::U32,
            10 => PixelType::F32,
            11 => PixelType::F64,
            _ => return None,
        })
    }

    fn bytes(self) -> usize {
        match self {
            PixelType::U8 | PixelType::I8 => 1,
            PixelType::I16 | PixelType::U16 => 2,
            PixelType::I32 | PixelType::U32 | PixelType::F32 => 4,
            PixelType::F64 => 8,
        }
    }

    fn name(self) -> &'static str {
        match self {
            PixelType::U8 => "UInt8",
            PixelType::I8 => "Int8",
            PixelType::I16 => "Int16",
            PixelType::U16 => "UInt16",
            PixelType::I32 => "Int32",
            PixelType::U32 => "UInt32",
            PixelType::F32 => "Float32",
            PixelType::F64 => "Float64",
        }
    }

    fn read(self, b: &[u8], little: bool) -> f64 {
        macro_rules! num {
            ($t:ty, $n:expr) => {{
                let mut a = [0u8; $n];
                a.copy_from_slice(&b[..$n]);
                if little { <$t>::from_le_bytes(a) as f64 } else { <$t>::from_be_bytes(a) as f64 }
            }};
        }
        match self {
            PixelType::U8 => f64::from(b[0]),
            PixelType::I8 => f64::from(b[0].cast_signed()),
            PixelType::I16 => num!(i16, 2),
            PixelType::U16 => num!(u16, 2),
            PixelType::I32 => num!(i32, 4),
            PixelType::U32 => num!(u32, 4),
            PixelType::F32 => num!(f32, 4),
            PixelType::F64 => num!(f64, 8),
        }
    }
}

/// One band of a tile.
#[derive(Debug)]
struct TileBand<'a> {
    pixel: PixelType,
    nodata: Option<f64>,
    data: &'a [u8],
}

/// A tile, as PostGIS's well-known binary for rasters gives it.
#[derive(Debug)]
struct Tile<'a> {
    little: bool,
    /// Its top-left corner and the size of its cells (down is negative for a north-up tile).
    origin: (f64, f64),
    scale: (f64, f64),
    width: usize,
    height: usize,
    bands: Vec<TileBand<'a>>,
}

impl<'a> Tile<'a> {
    fn parse(b: &'a [u8]) -> std::result::Result<Tile<'a>, String> {
        const HEAD: usize = 61;
        if b.len() < HEAD {
            return Err("a tile's header is cut short".into());
        }
        let little = match b[0] {
            0 => false,
            1 => true,
            _ => return Err("a tile's byte order isn't one PostGIS writes".into()),
        };
        let u16_at = |i: usize| if little { u16::from_le_bytes([b[i], b[i + 1]]) } else { u16::from_be_bytes([b[i], b[i + 1]]) };
        let f64_at = |i: usize| {
            let mut a = [0u8; 8];
            a.copy_from_slice(&b[i..i + 8]);
            if little { f64::from_le_bytes(a) } else { f64::from_be_bytes(a) }
        };
        if u16_at(1) != 0 {
            return Err("a tile's format version isn't 0".into());
        }
        let n_bands = usize::from(u16_at(3));
        let scale = (f64_at(5), f64_at(13));
        let origin = (f64_at(21), f64_at(29));
        if f64_at(37) != 0.0 || f64_at(45) != 0.0 {
            return Err("its tiles are turned (skewed), which RustGIS doesn't read".into());
        }
        let (width, height) = (usize::from(u16_at(57)), usize::from(u16_at(59)));
        if ![scale.0, scale.1, origin.0, origin.1].iter().all(|v| v.is_finite()) || scale.0 == 0.0 || scale.1 == 0.0 {
            return Err("a tile has no usable georeferencing".into());
        }
        let mut at = HEAD;
        let mut bands = Vec::with_capacity(n_bands.min(64));
        for _ in 0..n_bands {
            let flags = *b.get(at).ok_or("a tile's band is cut short")?;
            at += 1;
            if flags & 0x80 != 0 {
                return Err("a band is stored outside the database (out-db), which RustGIS doesn't read".into());
            }
            let pixel = PixelType::from_code(flags & 0x0f).ok_or("a band's pixel type isn't one PostGIS has")?;
            let size = pixel.bytes();
            let nd = b.get(at..at + size).ok_or("a tile's band is cut short")?;
            let nodata = (flags & 0x40 != 0).then(|| pixel.read(nd, little));
            at += size;
            let len = width.checked_mul(height).and_then(|n| n.checked_mul(size)).ok_or("a tile is too large")?;
            let data = b.get(at..at + len).ok_or("a tile's band is cut short")?;
            at += len;
            bands.push(TileBand { pixel, nodata, data });
        }
        Ok(Tile { little, origin, scale, width, height, bands })
    }
}

/// The raster being put together: each band's cells, empty until a tile is placed.
struct Mosaic {
    bounds: Bounds,
    cell: (f64, f64),
    width: u32,
    height: u32,
    data: Vec<Vec<f32>>,
    /// The first band's no-data value, which the cells no tile covers take (else NaN).
    nodata: Option<f64>,
    pixel: Option<PixelType>,
}

impl Mosaic {
    /// Puts each cell of `tile` in the cell of the raster its centre falls in.
    fn place(&mut self, tile: &Tile, bands: usize, cells: usize) -> Result<()> {
        if tile.bands.is_empty() {
            return Ok(());
        }
        if self.data.is_empty() {
            self.nodata = tile.bands[0].nodata;
            self.pixel = Some(tile.bands[0].pixel);
            let fill = self.nodata.map_or(f32::NAN, |v| v as f32);
            for _ in 0..bands {
                self.data.push(crate::raster::filled(self.width as usize, self.height as usize, fill)?);
            }
            debug_assert_eq!(self.data[0].len(), cells);
        }
        let (w, h) = (self.width as usize, self.height as usize);
        for (band, out) in tile.bands.iter().zip(self.data.iter_mut()) {
            let size = band.pixel.bytes();
            for row in 0..tile.height {
                let y = tile.origin.1 + (row as f64 + 0.5) * tile.scale.1;
                let r = ((self.bounds.3 - y) / self.cell.1).floor();
                if !(0.0..h as f64).contains(&r) {
                    continue;
                }
                for col in 0..tile.width {
                    let x = tile.origin.0 + (col as f64 + 0.5) * tile.scale.0;
                    let c = ((x - self.bounds.0) / self.cell.0).floor();
                    if !(0.0..w as f64).contains(&c) {
                        continue;
                    }
                    let i = (row * tile.width + col) * size;
                    let v = band.pixel.read(&band.data[i..i + size], tile.little);
                    // A tile's own no-data cell leaves what another tile put there.
                    if band.nodata == Some(v) {
                        continue;
                    }
                    out[r as usize * w + c as usize] = v as f32;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tile's well-known binary: little-endian, one band of bytes.
    pub(crate) fn tile(origin: (f64, f64), cell: f64, w: u16, h: u16, nodata: Option<u8>, pixels: &[u8]) -> Vec<u8> {
        let mut b = vec![1u8];
        b.extend(0u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        for v in [cell, -cell, origin.0, origin.1, 0.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(25832i32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.push(4 | if nodata.is_some() { 0x40 } else { 0 });
        b.push(nodata.unwrap_or(0));
        b.extend_from_slice(pixels);
        b
    }

    /// Two tiles side by side become one raster, each cell where its centre falls; a tile's
    /// no-data cell doesn't cover another's, and a cell no tile covers is no-data.
    #[test]
    fn tiles_are_put_together_by_where_their_cells_fall() {
        let a = tile((0.0, 2.0), 1.0, 2, 2, Some(0), &[1, 2, 3, 0]);
        let b = tile((2.0, 2.0), 1.0, 1, 1, Some(0), &[5]);
        let mut m =
            Mosaic { bounds: (0.0, 0.0, 3.0, 2.0), cell: (1.0, 1.0), width: 3, height: 2, data: Vec::new(), nodata: None, pixel: None };
        for t in [&a, &b] {
            m.place(&Tile::parse(t).unwrap(), 1, 6).unwrap();
        }
        assert_eq!(m.data[0], [1.0, 2.0, 5.0, 3.0, 0.0, 0.0]);
        assert_eq!((m.nodata, m.pixel), (Some(0.0), Some(PixelType::U8)));
        // Read at twice the cell size: one cell of each two across and down.
        let mut m =
            Mosaic { bounds: (0.0, 0.0, 2.0, 2.0), cell: (2.0, 2.0), width: 1, height: 1, data: Vec::new(), nodata: None, pixel: None };
        m.place(&Tile::parse(&a).unwrap(), 1, 1).unwrap();
        assert_eq!(m.data[0].len(), 1);
        assert!([1.0, 2.0, 3.0].contains(&m.data[0][0]));
    }

    /// A tile whose bytes are fewer than its header says, of another format version, stored
    /// outside the database or turned, is refused before a pixel is read.
    #[test]
    fn a_tile_that_doesnt_hold_what_it_says_is_refused() {
        let good = tile((0.0, 1.0), 1.0, 2, 1, None, &[1, 2]);
        assert!(Tile::parse(&good).is_ok());
        assert!(Tile::parse(&good[..good.len() - 1]).unwrap_err().contains("cut short"));
        assert!(Tile::parse(&good[..40]).unwrap_err().contains("cut short"));
        let mut version = good.clone();
        version[1] = 1;
        assert!(Tile::parse(&version).unwrap_err().contains("version"));
        let mut outdb = good.clone();
        outdb[61] |= 0x80;
        assert!(Tile::parse(&outdb).unwrap_err().contains("out-db"));
        let mut skewed = good.clone();
        skewed[37..45].copy_from_slice(&0.5f64.to_le_bytes());
        assert!(Tile::parse(&skewed).unwrap_err().contains("skewed"));
        let mut kind = good;
        kind[61] = 9;
        assert!(Tile::parse(&kind).unwrap_err().contains("pixel type"));
    }

    /// The finest resolution that fits is read: the table's own, else its overview (made by
    /// `ST_CreateOverview`, as `raster2pgsql -l` makes one), else the coarsest every few cells;
    /// a coarser read says the whole raster's size. `RUSTGIS_TEST_POSTGIS` must allow creating
    /// tables in a database with `postgis_raster`.
    #[test]
    #[ignore = "needs a live PostGIS database with postgis_raster and table creation rights in RUSTGIS_TEST_POSTGIS"]
    fn postgis_live_raster_reads_the_finest_resolution_that_fits() {
        let Ok(dsn) = std::env::var("RUSTGIS_TEST_POSTGIS") else { return };
        let crate::source::duckdb::Database::Postgres(dsn) = crate::source::duckdb::Database::parse(&dsn) else {
            panic!("not a connection")
        };
        let conn = super::super::connect_writable(&dsn, true).unwrap_or_else(|e| panic!("{e}"));
        let name = format!("rustgis_raster_levels_{}", std::process::id());
        struct Dropped<'a>(&'a Conn, String);
        impl Drop for Dropped<'_> {
            fn drop(&mut self) {
                let _ = self
                    .0
                    .with(|c| c.batch_execute(&format!("DROP TABLE IF EXISTS public.{0}; DROP TABLE IF EXISTS public.o_2_{0}", self.1)));
            }
        }
        let _dropped = Dropped(&conn, name.clone());
        conn.with(|c| {
            c.batch_execute(&format!(
                "CREATE EXTENSION IF NOT EXISTS postgis_raster;
                 CREATE TABLE public.{name} (rid serial PRIMARY KEY, rast raster);
                 INSERT INTO public.{name} (rast) VALUES (ST_SetValues(ST_AddBand(ST_MakeEmptyRaster(4, 4, 0, 4, 1, -1, 0, 0, 25832), '16BUI'::text, 0, 9999),
                     1, 1, 1, ARRAY[[1, 1, 2, 2], [1, 1, 2, 2], [3, 3, 4, 4], [3, 3, 4, 4]]::double precision[][]));
                 SELECT AddRasterConstraints('public'::name, '{name}'::name, 'rast'::name);
                 SELECT ST_CreateOverview('public.{name}'::regclass, 'rast', 2);"
            ))
        })
        .unwrap_or_else(|e| panic!("{e}"));
        let t = find_raster_table(&conn, &name).unwrap().expect("the raster table");
        let whole = read(&conn, &t, 16).unwrap();
        assert_eq!((whole.width, whole.height, whole.overview, whole.data_type.as_str()), (4, 4, None, "UInt16"));
        assert_eq!(whole.nodata, Some(9999.0));
        let half = read(&conn, &t, 4).unwrap();
        assert_eq!((half.width, half.height, half.overview), (2, 2, Some((4, 4))));
        assert_eq!(half.bands[0].data, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(half.transform.pixel_width, 2.0);
        let step = read(&conn, &t, 1).unwrap();
        assert_eq!((step.width, step.height, step.overview), (1, 1, Some((4, 4))));
        // The overview table is a raster table of its own, and a name of no raster table is none.
        assert!(find_raster_table(&conn, &format!("o_2_{name}")).unwrap().is_some());
        assert!(find_raster_table(&conn, "no_such_raster_table").unwrap().is_none());
    }

    /// The cells across and down an extent, a hair past a whole number not counted as one more.
    #[test]
    fn grid_size_rounds_a_hair_but_not_a_part() {
        assert_eq!(grid_size((0.0, 0.0, 6000.0, 6000.0), (1.0, 1.0)), Some((6000, 6000)));
        assert_eq!(grid_size((0.0, 0.0, 6_000.000_000_1, 6000.0), (4.0, 4.0)), Some((1500, 1500)));
        assert_eq!(grid_size((0.0, 0.0, 10.0, 10.0), (4.0, 4.0)), Some((3, 3)));
        assert_eq!(grid_size((0.0, 0.0, 0.0, 10.0), (1.0, 1.0)), None);
    }
}
