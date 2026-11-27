//! The sidebar's file tree: directories as headings, files indented beneath them.

use corex_core::repo::ChangedFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Directory {
        name: String,
        depth: usize,
    },
    File {
        index: usize,
        name: String,
        depth: usize,
    },
}

#[derive(Default)]
struct Node<'a> {
    directories: Vec<(&'a str, Node<'a>)>,
    files: Vec<(usize, &'a str)>,
}

/// Lists directories and files in review order. A chain of directories that only holds
/// one directory shares a row, as in `crates/corex/src/`, so deep paths keep their names.
pub fn build(files: &[ChangedFile]) -> Vec<Entry> {
    let mut root = Node::default();
    for (index, file) in files.iter().enumerate() {
        let mut parts: Vec<&str> = file.path.split('/').collect();
        let name = parts.pop().unwrap_or_default();
        let mut node = &mut root;
        for part in parts {
            let position = match node
                .directories
                .iter()
                .position(|(directory, _)| *directory == part)
            {
                Some(position) => position,
                None => {
                    node.directories.push((part, Node::default()));
                    node.directories.len() - 1
                }
            };
            node = &mut node.directories[position].1;
        }
        node.files.push((index, name));
    }
    let mut entries = Vec::new();
    walk(&root, 0, &mut entries);
    entries
}

/// Review order puts directories before files at every level, so this keeps that order.
fn walk(node: &Node, depth: usize, entries: &mut Vec<Entry>) {
    for (name, child) in &node.directories {
        let mut name = format!("{name}/");
        let mut child = child;
        while let ([(next, grandchild)], []) =
            (child.directories.as_slice(), child.files.as_slice())
        {
            name.push_str(&format!("{next}/"));
            child = grandchild;
        }
        entries.push(Entry::Directory { name, depth });
        walk(child, depth + 1, entries);
    }
    for (index, name) in &node.files {
        entries.push(Entry::File {
            index: *index,
            name: (*name).to_owned(),
            depth,
        });
    }
}
