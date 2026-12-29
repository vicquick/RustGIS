//! A layer's named styles, as QGIS's style manager keeps them: one layer, several ways of drawing
//! it, one of them drawn now. The layer's own fields are the style drawn now ([`LayerStyles::current`]);
//! each other style keeps what [`StyleLook`] takes of the layer, and switching to it puts that back
//! and keeps the one left in its place. A layer with only its one style keeps no list.

use serde::{Deserialize, Serialize};

use crate::effects::{Blend, DropShadow, OuterGlow, Tone};
use crate::raster::RasterStyle;
use crate::symbology::{Labeling, LineStroke, MarkerRotation};
use crate::{HiddenFills, Layer, NoFill, Renderer};

/// The most styles a layer keeps.
pub const MAX_LAYER_STYLES: usize = 100;
/// The most characters of a style's name.
pub const MAX_LAYER_STYLE_NAME: usize = 120;
/// The name of a layer's style before it has others, as QGIS names it.
pub const DEFAULT_STYLE: &str = "default";

/// A layer's styles in their order, and which one it is drawn with now.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(from = "SavedStyles")]
pub struct LayerStyles {
    /// The name of the style the layer is drawn with now: its fields hold it.
    pub current: String,
    /// Every style, the one drawn now too (with no look of its own: the layer's fields are it).
    pub styles: Vec<NamedStyle>,
}

/// [`LayerStyles`] as a file has them, before they are made to hold together.
#[derive(Deserialize)]
struct SavedStyles {
    current: String,
    #[serde(default)]
    styles: Vec<NamedStyle>,
}

impl From<SavedStyles> for LayerStyles {
    /// The styles a layer can switch between: each named once, every one but the current with a
    /// look, the current without (the layer's own fields are it) and always among them.
    fn from(saved: SavedStyles) -> Self {
        let current = style_name(&saved.current).unwrap_or_else(|_| DEFAULT_STYLE.into());
        let mut styles: Vec<NamedStyle> = Vec::new();
        for s in saved.styles {
            let Ok(name) = style_name(&s.name) else { continue };
            let is_current = name.eq_ignore_ascii_case(&current);
            if styles.iter().any(|t| t.name.eq_ignore_ascii_case(&name)) || (s.look.is_none() && !is_current) {
                continue;
            }
            styles.push(if is_current { NamedStyle { name: current.clone(), look: None } } else { NamedStyle { name, look: s.look } });
        }
        if !styles.iter().any(|s| s.name == current) {
            styles.insert(0, NamedStyle { name: current.clone(), look: None });
        }
        // Past the limit, the current one stays.
        while styles.len() > MAX_LAYER_STYLES {
            let Some(at) = styles.iter().rposition(|s| s.name != current) else { break };
            styles.remove(at);
        }
        LayerStyles { current, styles }
    }
}

/// One style of a layer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NamedStyle {
    pub name: String,
    /// What the layer is drawn with in this style; `None` for the style drawn now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Box<StyleLook>>,
}

/// What a style takes of a layer: how it is drawn, not what it draws (the fields that say how a
/// layer is drawn, as Copy Symbology takes them, and its labels).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StyleLook {
    #[serde(deserialize_with = "super::de_renderer_counted")]
    pub renderer: Renderer,
    pub labels: Labeling,
    pub transparency: f32,
    #[serde(default)]
    pub blend: Blend,
    #[serde(default, skip_serializing_if = "Blend::is_normal")]
    pub feature_blend: Blend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<OuterGlow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::symbology::de_strokes")]
    pub line_strokes: Vec<LineStroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "crate::fills::de_fills")]
    pub fill_layers: Vec<crate::fills::FillLayer>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "super::de_no_fill")]
    pub no_fill: Option<NoFill>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "super::de_hidden_fills")]
    pub hidden_fills: Option<HiddenFills>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stroke_levels: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::fills::de_level")]
    pub fill_outline_level: Option<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merged: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::symbology::de_marker_rotation")]
    pub marker_rotation: Option<MarkerRotation>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::diagram::de_diagram")]
    pub diagram: Option<crate::diagram::DiagramSettings>,
    #[serde(default, skip_serializing_if = "crate::symbol_by::SymbolBy::is_empty", deserialize_with = "crate::symbol_by::de_symbol_by")]
    pub symbol_by: crate::symbol_by::SymbolBy,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::symbol_by::de_size_by")]
    pub size_by: Option<crate::symbol_by::SizeBy>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "super::de_reference_scale")]
    pub reference_scale: Option<f64>,
    /// The scales it draws between, as QGIS keeps them in a style ([`Layer::min_scale`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregation: Option<crate::effects::Aggregation>,
    /// Its polygons stood up, as QGIS's 2.5D renderer does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extrusion: Option<crate::effects::Extrusion>,
    /// A raster's style; `None` for a feature layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster: Option<RasterStyle>,
}

impl StyleLook {
    /// How `l` is drawn now.
    pub fn of(l: &Layer) -> StyleLook {
        StyleLook {
            renderer: l.renderer.clone(),
            labels: l.labels.clone(),
            transparency: l.transparency,
            blend: l.blend,
            feature_blend: l.feature_blend,
            shadow: l.shadow,
            glow: l.glow,
            tone: l.tone.clone(),
            line_strokes: l.line_strokes.clone(),
            fill_layers: l.fill_layers.clone(),
            no_fill: l.no_fill,
            hidden_fills: l.hidden_fills.clone(),
            stroke_levels: l.stroke_levels,
            fill_outline_level: l.fill_outline_level,
            merged: l.merged,
            inverted: l.inverted,
            marker_rotation: l.marker_rotation.clone(),
            diagram: l.diagram.clone(),
            symbol_by: l.symbol_by.clone(),
            size_by: l.size_by.clone(),
            reference_scale: l.reference_scale,
            min_scale: l.min_scale,
            max_scale: l.max_scale,
            aggregation: l.aggregation.clone(),
            extrusion: l.extrusion.clone(),
            raster: l.raster.as_ref().map(|r| r.style.clone()),
        }
    }

    /// How `l` would be drawn with its symbols (or raster colouring) alone: opaque, at every scale,
    /// with a new layer's labels and no effects. What a style read from a file is put on, so what
    /// it doesn't set isn't taken from the style drawn before.
    pub fn plain(l: &Layer) -> StyleLook {
        StyleLook {
            renderer: l.renderer.clone(),
            labels: Labeling::default_for(&l.dataset),
            transparency: 0.0,
            blend: Blend::default(),
            feature_blend: Blend::default(),
            shadow: None,
            glow: None,
            tone: None,
            line_strokes: Vec::new(),
            fill_layers: Vec::new(),
            no_fill: None,
            hidden_fills: None,
            stroke_levels: false,
            fill_outline_level: None,
            merged: false,
            inverted: false,
            marker_rotation: None,
            diagram: None,
            symbol_by: Default::default(),
            size_by: None,
            reference_scale: None,
            min_scale: None,
            max_scale: None,
            aggregation: None,
            extrusion: None,
            raster: l.raster.as_ref().map(|r| r.style.clone()),
        }
    }

    /// Draws `l` as this look says.
    pub fn put(self, l: &mut Layer) {
        l.renderer = self.renderer;
        l.labels = self.labels;
        l.transparency = self.transparency;
        l.blend = self.blend;
        l.feature_blend = self.feature_blend;
        l.shadow = self.shadow;
        l.glow = self.glow;
        l.tone = self.tone;
        l.line_strokes = self.line_strokes;
        l.fill_layers = self.fill_layers;
        l.no_fill = self.no_fill;
        l.hidden_fills = self.hidden_fills;
        l.stroke_levels = self.stroke_levels;
        l.fill_outline_level = self.fill_outline_level;
        l.merged = self.merged;
        if !l.merged {
            // Its kept merge goes, as when the setting is turned off.
            l.release_merged();
        }
        l.inverted = self.inverted;
        l.marker_rotation = self.marker_rotation;
        l.diagram = self.diagram;
        l.symbol_by = self.symbol_by;
        l.size_by = self.size_by;
        l.reference_scale = self.reference_scale;
        l.min_scale = self.min_scale;
        l.max_scale = self.max_scale;
        l.aggregation = self.aggregation;
        l.extrusion = self.extrusion;
        if let (Some(raster), Some(style)) = (l.raster.as_mut(), self.raster) {
            raster.set_explicit_style(style);
        }
    }
}

/// A style's name as given, trimmed; refused when blank or past the limit.
pub fn style_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a style needs a name".into());
    }
    let length = name.chars().count();
    if length > MAX_LAYER_STYLE_NAME {
        return Err(format!("name is {length} characters: a layer's style takes at most {MAX_LAYER_STYLE_NAME}"));
    }
    Ok(name.to_string())
}

impl Layer {
    /// The names of its styles in their order: [`DEFAULT_STYLE`] alone for one with no others.
    pub fn style_names(&self) -> Vec<&str> {
        match &self.styles {
            Some(s) => s.styles.iter().map(|s| s.name.as_str()).collect(),
            None => vec![DEFAULT_STYLE],
        }
    }

    /// The name of the style it is drawn with now.
    pub fn current_style(&self) -> &str {
        self.styles.as_ref().map_or(DEFAULT_STYLE, |s| s.current.as_str())
    }

    /// Its style called `name` (ignoring case), by the name it has.
    pub fn style_named(&self, name: &str) -> Option<&str> {
        self.style_names().into_iter().find(|n| n.eq_ignore_ascii_case(name.trim()))
    }

    /// Whether it has styles other than the one it is drawn with.
    pub fn has_other_styles(&self) -> bool {
        self.styles.as_ref().is_some_and(|s| s.styles.len() > 1)
    }

    /// The features, by id, with labels moved by hand in the styles it isn't drawn with.
    pub fn other_moves(&self) -> impl Iterator<Item = u64> + '_ {
        let looks = self.styles.iter().flat_map(|s| &s.styles).filter_map(|s| s.look.as_ref());
        looks.flat_map(|look| look.labels.in_order()).flat_map(|class| class.moved.iter().map(|m| m.id))
    }

    /// Keeps only the labels moved by hand that `keep` says, by feature id, in the styles it isn't
    /// drawn with: the ones drawn now are in [`Layer::labels`].
    pub fn retain_other_moves(&mut self, keep: impl Fn(u64) -> bool) {
        for look in self.styles.iter_mut().flat_map(|s| &mut s.styles).filter_map(|s| s.look.as_mut()) {
            for class in std::iter::once(&mut look.labels.default).chain(&mut look.labels.classes) {
                class.moved.retain(|m| keep(m.id));
            }
        }
    }

    fn styles_mut(&mut self) -> &mut LayerStyles {
        self.styles.get_or_insert_with(|| LayerStyles {
            current: DEFAULT_STYLE.into(),
            styles: vec![NamedStyle { name: DEFAULT_STYLE.into(), look: None }],
        })
    }

    /// Adds a style called `name`, drawn as the layer is drawn now, and draws the layer with it
    /// (QGIS's Add): the style drawn until now keeps how it looks. Returns the name it took.
    pub fn add_style(&mut self, name: &str) -> Result<String, String> {
        let name = style_name(name)?;
        if self.style_named(&name).is_some() {
            return Err(format!("{} already has a style '{name}'", self.name));
        }
        if self.style_names().len() >= MAX_LAYER_STYLES {
            return Err(format!("a layer keeps at most {MAX_LAYER_STYLES} styles"));
        }
        let look = StyleLook::of(self);
        let styles = self.styles_mut();
        let current = styles.current.clone();
        if let Some(s) = styles.styles.iter_mut().find(|s| s.name == current) {
            s.look = Some(Box::new(look));
        }
        styles.styles.push(NamedStyle { name: name.clone(), look: None });
        styles.current.clone_from(&name);
        Ok(name)
    }

    /// Draws the layer with its style called `name`; the style it leaves keeps how the layer was
    /// drawn. False when it is drawn with that style already.
    pub fn use_style(&mut self, name: &str) -> Result<bool, String> {
        let name = self.style_named(name).map(str::to_string).ok_or_else(|| format!("{} has no style '{}'", self.name, name.trim()))?;
        if name == self.current_style() {
            return Ok(false);
        }
        let now = StyleLook::of(self);
        let styles = self.styles_mut();
        let current = styles.current.clone();
        let mut wanted = None;
        for s in &mut styles.styles {
            if s.name == current {
                s.look = Some(Box::new(now.clone()));
            } else if s.name == name {
                wanted = s.look.take();
            }
        }
        styles.current.clone_from(&name);
        if let Some(look) = wanted {
            look.put(self);
        }
        Ok(true)
    }

    /// Renames its style `name` to `new_name`; returns the name it had.
    pub fn rename_style(&mut self, name: &str, new_name: &str) -> Result<String, String> {
        let old = self.style_named(name).map(str::to_string).ok_or_else(|| format!("{} has no style '{}'", self.name, name.trim()))?;
        let new_name = style_name(new_name)?;
        if self.style_named(&new_name).is_some_and(|n| n != old) {
            return Err(format!("{} already has a style '{new_name}'", self.name));
        }
        let styles = self.styles_mut();
        if styles.current == old {
            styles.current.clone_from(&new_name);
        }
        if let Some(s) = styles.styles.iter_mut().find(|s| s.name == old) {
            s.name = new_name;
        }
        Ok(old)
    }

    /// Removes its style `name`; one drawn now gives way to the first other. Its last style stays.
    /// Returns the name it had, and the style drawn after.
    pub fn remove_style(&mut self, name: &str) -> Result<(String, String), String> {
        let old = self.style_named(name).map(str::to_string).ok_or_else(|| format!("{} has no style '{}'", self.name, name.trim()))?;
        if self.style_names().len() < 2 {
            return Err(format!("{} keeps at least one style", self.name));
        }
        if old == self.current_style() {
            let next = self.style_names().into_iter().find(|n| *n != old).map(str::to_string).unwrap_or_default();
            self.use_style(&next)?;
        }
        let styles = self.styles_mut();
        styles.styles.retain(|s| s.name != old);
        Ok((old, self.current_style().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustgis_data::{Dataset, GeometryType};

    fn layer() -> Layer {
        Layer::new(1, Dataset::new("roads", GeometryType::Polyline, vec![]))
    }

    #[test]
    fn a_layer_switches_between_its_styles_and_each_keeps_how_it_was_drawn() {
        let mut l = layer();
        assert_eq!(l.style_names(), [DEFAULT_STYLE]);
        l.transparency = 0.25;
        assert_eq!(l.add_style("Night").unwrap(), "Night");
        assert_eq!(l.current_style(), "Night");
        assert_eq!(l.transparency, 0.25, "a new style starts as the layer is drawn");
        l.transparency = 0.75;
        assert!(l.use_style("DEFAULT").unwrap());
        assert_eq!((l.current_style(), l.transparency), (DEFAULT_STYLE, 0.25));
        assert!(!l.use_style("default").unwrap(), "already drawn with it");
        assert!(l.use_style("night").unwrap());
        assert_eq!(l.transparency, 0.75);
        assert!(l.add_style(" night ").unwrap_err().contains("already has"));
        assert!(l.use_style("Day").is_err());
        let text = serde_json::to_string(&l).unwrap();
        let back: Layer = serde_json::from_str(&text).unwrap();
        assert_eq!(back.style_names(), [DEFAULT_STYLE, "Night"]);
        assert_eq!(back.current_style(), "Night");
    }

    /// A file's list that doesn't hold together opens as one the layer can switch in.
    #[test]
    fn a_saved_list_of_styles_is_made_to_hold_together() {
        let mut l = layer();
        l.add_style("Night").unwrap();
        let mut v = serde_json::to_value(&l).unwrap();
        let look = v["styles"]["styles"][0]["look"].clone();
        assert!(look.is_object());
        v["styles"] = serde_json::json!({"current": "Gone", "styles": [
            {"name": "Day", "look": look}, {"name": "DAY", "look": look}, {"name": " ", "look": look}, {"name": "Empty"}]});
        let mut back: Layer = serde_json::from_value(v).unwrap();
        assert_eq!((back.current_style(), back.style_names()), ("Gone", vec!["Gone", "Day"]));
        assert!(back.use_style("Day").unwrap() && back.use_style("Gone").unwrap());
    }

    /// A style holds whether polygons stand up: switching to one without it lays them down.
    #[test]
    fn a_style_keeps_its_extrusion_scale_range_and_feature_blend() {
        let mut l = layer();
        l.add_style("Flat").unwrap();
        l.use_style("default").unwrap();
        l.min_scale = Some(5000.0);
        l.extrusion = Some(Default::default());
        l.feature_blend = Blend::Multiply;
        l.use_style("Flat").unwrap();
        assert!(l.extrusion.is_none() && l.min_scale.is_none() && l.feature_blend.is_normal());
        l.use_style("default").unwrap();
        assert!(l.extrusion.is_some() && l.min_scale == Some(5000.0) && l.feature_blend == Blend::Multiply);
    }

    #[test]
    fn a_renamed_or_removed_style_moves_what_the_layer_is_drawn_with() {
        let mut l = layer();
        l.add_style("Night").unwrap();
        l.transparency = 0.5;
        assert_eq!(l.rename_style("night", "Dark").unwrap(), "Night");
        assert_eq!(l.current_style(), "Dark");
        assert!(l.rename_style("Dark", "default").unwrap_err().contains("already has"));
        assert_eq!(l.remove_style("Dark").unwrap(), ("Dark".into(), DEFAULT_STYLE.into()));
        assert_eq!(l.transparency, 0.0, "the style left draws the layer");
        assert!(l.remove_style("default").unwrap_err().contains("at least one"));
        assert!(style_name(&"x".repeat(MAX_LAYER_STYLE_NAME + 1)).is_err());
    }
}
