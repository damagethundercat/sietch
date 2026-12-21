use super::*;
use std::time::SystemTime;
type Key = (PathBuf, SystemTime, u64);
struct Tag {
    name: String,
    category: i64,
    count: u64,
    description: String,
}
struct TagIndex {
    key: Key,
    root: Option<PathBuf>,
    tags: Vec<Tag>,
    text: String,
    offsets: Vec<(usize, usize)>,
}
static CACHE: Mutex<Option<TagIndex>> = Mutex::new(None);
fn normalize(s: &str) -> String {
    s.trim().replace('_', " ").to_lowercase()
}

fn discover(root: &Path) -> Option<PathBuf> {
    let mut pending = vec![(root.to_owned(), 0)];
    let mut best = None;
    while let Some((dir, depth)) = pending.pop() {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.')
                || name.ends_with(".disabled")
                || matches!(name.as_str(), "__pycache__" | "node_modules")
            {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && depth < 3 {
                pending.push((e.path(), depth + 1));
                continue;
            }
            if !kind.is_file()
                || !name.ends_with(".csv")
                || !["danbooru", "tags", "e621"]
                    .iter()
                    .any(|k| name.contains(k))
            {
                continue;
            }
            let size = e.metadata().map_or(0, |m| m.len());
            if size <= 50 * 1024 {
                continue;
            }
            let Ok(mut reader) = csv::Reader::from_path(e.path()) else {
                continue;
            };
            let Ok(h) = reader.headers() else { continue };
            let rank = if h.iter().take(3).eq(["name", "category", "post_count"]) {
                1 + u8::from(h.get(3) == Some("description"))
            } else {
                0
            };
            best = best.max(Some((rank, size, e.path())));
        }
    }
    best.map(|(_, _, path)| path)
}
impl TagIndex {
    fn load(key: Key, root: Option<PathBuf>) -> Result<Self> {
        let mut tags = vec![];
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_path(&key.0)?;
        let mut row = csv::StringRecord::new();
        while reader.read_record(&mut row)? {
            let Some(count) = row.get(2).and_then(|s| s.parse().ok()) else {
                continue;
            };
            let name = row[0].trim();
            if name.is_empty() {
                continue;
            }
            tags.push(Tag {
                name: name.into(),
                category: row[1].parse().unwrap_or(0),
                count,
                description: row.get(3).unwrap_or("").into(),
            });
        }
        tags.sort_by_key(|t| std::cmp::Reverse(t.count));
        let mut text = String::new();
        let mut offsets = vec![];
        for tag in &tags {
            let start = text.len();
            text.push_str(&normalize(&tag.name));
            offsets.push((start, text.len()));
            text.push('\0');
            text.push_str(&normalize(&tag.description));
            text.push('\0');
        }
        Ok(Self {
            key,
            root,
            tags,
            text,
            offsets,
        })
    }
    fn query(&self, q: &str, limit: usize) -> V {
        // Search one contiguous buffer. Each bucket retains popularity order.
        let mut buckets: [Vec<usize>; 4] = Default::default();
        let mut total = 0;
        if q.is_empty() {
            total = self.tags.len();
            buckets[0].extend(0..limit.min(total));
        } else if !q.contains('\0') {
            let finder = memchr::memmem::Finder::new(q.as_bytes());
            let mut cursor = 0;
            let mut i = 0;
            while let Some(found) = finder.find(&self.text.as_bytes()[cursor..]) {
                let pos = cursor + found;
                while self.offsets.get(i + 1).is_some_and(|&(s, _)| s <= pos) {
                    i += 1
                }
                cursor = self.offsets.get(i + 1).map_or(self.text.len(), |&(s, _)| s);
                let (start, end) = self.offsets[i];
                let rank = if pos == start {
                    usize::from(pos + q.len() != end)
                } else if pos < end {
                    2
                } else {
                    3
                };
                if buckets[rank].len() < limit {
                    buckets[rank].push(i)
                }
                total += 1;
            }
        }
        let items = buckets
            .into_iter()
            .flatten()
            .take(limit)
            .map(|i| {
                let t = &self.tags[i];
                json!({
                    "name": t.name, "category": t.category,
                    "postCount": t.count, "description": t.description
                })
            })
            .collect::<Vec<_>>();
        json!({"items":items,"total":total,"source":self.key.0})
    }
}
pub fn search(c: &V, p: &V) -> Result<V> {
    let mut cache = CACHE.lock().unwrap();
    let mut root = None;
    let path = if let Some(s) = field(c, "tagsPath") {
        Some(PathBuf::from(s))
    } else {
        root = discovery::dir(c).map(|d| d.join("custom_nodes"));
        root.as_ref().and_then(|dir| {
            cache
                .as_ref()
                .filter(|i| i.root == root && i.key.0.is_file())
                .map(|i| i.key.0.clone())
                .or_else(|| discover(dir))
        })
    };
    let Some(path) = path else {
        return Ok(json!({"items":[],"total":0,"source":null}));
    };
    let meta = fs::metadata(&path)?;
    let key = (path, meta.modified()?, meta.len());
    if cache.as_ref().is_none_or(|i| i.key != key) {
        *cache = Some(TagIndex::load(key, root)?)
    }
    let limit = p["limit"].as_i64().unwrap_or(20).clamp(1, 50) as usize;
    Ok(cache
        .as_ref()
        .unwrap()
        .query(&normalize(field(p, "query").unwrap_or("")), limit))
}
