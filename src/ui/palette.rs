
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathSource {
    Explorer,
    FilePilot,
    Favorite,
    Recent,
    Everything,
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub path: String,
    pub display_name: String,
    pub source: PathSource,
    pub is_favorite: bool,
}

pub fn make_display_name(path: &str) -> String {
    let t = path.trim_end_matches('\\');
    if t.len() == 2 && t.ends_with(':') {
        return format!("{} drive", t.to_ascii_uppercase());
    }
    let p = std::path::Path::new(path);
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

pub fn filter_items<'a>(items: &'a [PaletteItem], query: &str) -> Vec<&'a PaletteItem> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    items
        .iter()
        .filter(|item| {
            let hay = item.path.to_ascii_lowercase();
            tokens.iter().all(|t| hay.contains(t))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_token_filtering_matches_substrings() {
        let items = vec![
            PaletteItem {
                path: r"D:\VSCode\PathSnap".to_string(),
                display_name: "PathSnap".to_string(),
                source: PathSource::Explorer,
                is_favorite: false,
            },
            PaletteItem {
                path: r"C:\Users\Alice\Documents".to_string(),
                display_name: "Documents".to_string(),
                source: PathSource::Recent,
                is_favorite: false,
            },
        ];
        let matched = filter_items(&items, "vscode snap");
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].display_name, "PathSnap");
    }
}
