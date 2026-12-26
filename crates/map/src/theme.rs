//! Map themes: named sets of a map's layers, each with the style it is drawn with, that a map can
//! be put into and that layout frames and map series pages can show without changing the map.

use serde::{Deserialize, Serialize};

use crate::Map;

/// Most themes a map takes.
pub const MAX_THEMES: usize = 500;
/// Most characters a theme's name takes.
pub const MAX_THEME_NAME: usize = 200;

/// A named set of layers: those listed are shown, every other layer of the map is hidden.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapTheme {
    pub name: String,
    #[serde(default)]
    pub layers: Vec<ThemeLayer>,
}

/// A layer a theme shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeLayer {
    /// The layer's id in the theme's map. One the map no longer has shows nothing.
    pub layer: u32,
    /// The project style it is drawn with, by name; none leaves it drawn as the map draws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// Whether `a` and `b` name the same theme: case and the space around them don't count.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Map {
    /// The theme named `name`, whatever its case.
    pub fn theme(&self, name: &str) -> Option<&MapTheme> {
        self.themes.iter().find(|t| same_name(&t.name, name))
    }

    /// Adds `theme`, in the place of the one of its name when there is one. Whether it replaced one.
    pub fn put_theme(&mut self, theme: MapTheme) -> bool {
        match self.themes.iter_mut().find(|t| same_name(&t.name, &theme.name)) {
            Some(old) => {
                *old = theme;
                true
            }
            None => {
                self.themes.push(theme);
                false
            }
        }
    }

    /// Removes the theme named `name`. Whether there was one.
    pub fn remove_theme(&mut self, name: &str) -> bool {
        let before = self.themes.len();
        self.themes.retain(|t| !same_name(&t.name, name));
        self.themes.len() != before
    }

    /// The layers the map shows now, their groups' boxes counted, as a theme's.
    pub fn shown_theme_layers(&self) -> Vec<ThemeLayer> {
        self.layers.iter().filter(|l| self.shows(l)).map(|l| ThemeLayer { layer: l.id, style: None }).collect()
    }

    /// Shows the layers `theme` lists and hides every other one. The groups holding a listed layer
    /// are shown too, or it would stay hidden; what else they hold has its own box unticked.
    pub fn show_theme(&mut self, theme: &MapTheme) {
        let listed: std::collections::HashSet<u32> = theme.layers.iter().map(|l| l.layer).collect();
        let mut open = std::collections::HashSet::new();
        for layer in self.layers.iter().filter(|l| listed.contains(&l.id)) {
            open.extend(self.groups_of(layer.id).iter().map(|g| g.id));
        }
        for layer in &mut self.layers {
            layer.visible = listed.contains(&layer.id);
        }
        for group in self.groups.iter_mut().filter(|g| open.contains(&g.id)) {
            group.visible = true;
        }
    }

    /// A copy of this map to draw `theme` on, its layers' visibility set, called `name` where maps
    /// are told apart by name. Texts on it still print this map's name ([`Map::shown_name`]). Its
    /// layers keep their identities and read for themselves, as those of [`Map::detach_reads`]
    /// do. The copy's own identity is made of this map's and the theme's: work kept by map (a
    /// relief's cast shadows) is told apart from the map's, and found again by the next copy.
    pub fn themed(&self, theme: &MapTheme, name: String) -> Map {
        let mut copy = self.clone();
        copy.detach_reads();
        copy.show_theme(theme);
        copy.themes = Vec::new();
        copy.printed_name = Some(self.shown_name().to_string());
        copy.name = name;
        // FNV-1a: the same in every run and on every platform. Identities are counted up from 1,
        // so the top bit keeps these apart from them.
        let folded = theme.name.trim().to_lowercase();
        let hash = self
            .instance_id
            .to_le_bytes()
            .into_iter()
            .chain(folded.bytes())
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
        copy.instance_id = hash | (1 << 63);
        copy
    }

    /// The name texts print for this map: its own, or on a copy drawn for a theme the name of the
    /// map it was made of.
    pub fn shown_name(&self) -> &str {
        self.printed_name.as_deref().unwrap_or(&self.name)
    }
}

#[cfg(test)]
mod tests {
    use rustgis_data::{Dataset, GeometryType};

    use super::*;
    use crate::{Layer, LayerGroup};

    fn map() -> Map {
        let mut map = Map::new("Plan");
        for id in 1..=3 {
            map.layers.push(Layer::new(id, Dataset::new(format!("L{id}"), GeometryType::Point, vec![])));
        }
        map
    }

    fn theme(name: &str, layers: &[u32]) -> MapTheme {
        MapTheme { name: name.into(), layers: layers.iter().map(|&layer| ThemeLayer { layer, style: None }).collect() }
    }

    fn shown(map: &Map) -> Vec<u32> {
        map.layers.iter().filter(|l| map.shows(l)).map(|l| l.id).collect()
    }

    /// Themes come back as they were saved, and a map without one is written as before there were
    /// any.
    #[test]
    fn themes_round_trip_and_a_map_without_one_keeps_its_bytes() {
        let mut m = map();
        let bare = serde_json::to_string(&m).unwrap();
        assert!(!bare.contains("themes") && !bare.contains("printed_name"), "{bare}");
        let read: Map = serde_json::from_str(&bare).unwrap();
        assert!(read.themes.is_empty());
        assert_eq!(serde_json::to_string(&read).unwrap(), bare);

        let mut styled = theme("Survey", &[1, 3]);
        styled.layers[1].style = Some("Bold".into());
        m.put_theme(styled.clone());
        let text = serde_json::to_string(&m).unwrap();
        assert!(text.contains(r#""themes":[{"name":"Survey","layers":[{"layer":1},{"layer":3,"style":"Bold"}]}]"#), "{text}");
        let read: Map = serde_json::from_str(&text).unwrap();
        assert_eq!(read.themes, [styled]);
    }

    /// A theme is found, replaced and removed whatever its name's case.
    #[test]
    fn a_theme_is_named_whatever_its_case() {
        let mut m = map();
        assert!(!m.put_theme(theme("Übersicht", &[1])));
        assert!(m.put_theme(theme("übersicht", &[2])));
        assert_eq!(m.themes.len(), 1);
        assert_eq!(m.theme(" ÜBERSICHT ").map(|t| t.layers[0].layer), Some(2));
        assert!(m.remove_theme("ÜBERSICHT") && !m.remove_theme("Übersicht"));
    }

    /// The layers listed are shown, in a group that was off too, and the others hidden; a layer
    /// the map doesn't have is passed over.
    #[test]
    fn a_theme_shows_its_layers_alone() {
        let mut m = map();
        m.groups.push(
            serde_json::from_value::<LayerGroup>(serde_json::json!({"id": 9, "name": "G", "visible": false, "children": [2, 3]})).unwrap(),
        );
        assert_eq!(shown(&m), [1]);
        assert_eq!(m.shown_theme_layers(), theme("", &[1]).layers);
        m.show_theme(&theme("T", &[2, 77]));
        assert_eq!(shown(&m), [2]);
    }

    /// The copy a theme is drawn on has a name and an identity of its own, the same each time it
    /// is made, and prints the map's name; the map stays as it was.
    #[test]
    fn a_themed_copy_leaves_the_map_as_it_was() {
        let m = map();
        let copy = m.themed(&theme("A", &[2]), "Plan (A)".into());
        assert_eq!((shown(&copy), shown(&m)), (vec![2], vec![1, 2, 3]));
        assert_eq!((copy.name.as_str(), copy.shown_name(), m.shown_name()), ("Plan (A)", "Plan", "Plan"));
        assert_eq!(copy.layers[0].instance_id(), m.layers[0].instance_id());
        let id = |name: &str| m.themed(&theme(name, &[2]), String::new()).instance_id();
        assert_eq!(id("A"), id("a"));
        assert!(id("A") != id("B") && id("A") != m.instance_id());
    }
}
