//! A Twig-sablon nevei: a sablon neve a `templates/` (vagy `views/`) mappához relatív út (`blog/show.html.twig`),
//! ahogy az `extends` / `include` / `import` is írja; a `@Namespace/…` név fájlra nem oldódik fel.

/// A sablon-gyökér mappák.
const ROOTS: [&str; 2] = ["templates", "views"];

/// Az útban az utolsó sablon-gyökér: (a gyökér mappa neve, a gyökér utáni rész).
fn split_root(path: &str) -> Option<(&'static str, &str)> {
    ROOTS
        .iter()
        .filter_map(|root| {
            let needle = format!("{root}/");
            let at = path
                .match_indices(&needle)
                .filter(|(at, _)| *at == 0 || path.as_bytes()[at - 1] == b'/')
                .map(|(at, _)| at)
                .last()?;
            Some((at, *root, &path[at + needle.len()..]))
        })
        .max_by_key(|(at, _, _)| *at)
        .map(|(_, root, name)| (root, name))
}

/// Egy sablon-fájl neve (`/p/templates/blog/show.html.twig` → `blog/show.html.twig`); gyökér nélkül a fájlnév.
pub(crate) fn view_name(path: &str) -> String {
    let path = path.replace('\\', "/");
    match split_root(&path) {
        Some((_, name)) => name.to_owned(),
        None => path.rsplit('/').next().unwrap_or(&path).to_owned(),
    }
}

/// A sablon-hivatkozás egységes alakja (a kezdő `/` nélkül).
pub(super) fn normalize(spec: &str) -> String {
    spec.trim().trim_start_matches('/').to_owned()
}

/// A hivatkozott sablon fájlja a projekthez relatív úton (`templates/base.html.twig`), a hivatkozó sablon
/// gyökere szerint; `@Namespace/…` névre és gyökér nélküli hivatkozóra `None`.
pub(super) fn template_file(spec: &str, from: &str) -> Option<String> {
    let spec = normalize(spec);
    if spec.is_empty() || spec.starts_with('@') {
        return None;
    }
    let from = from.replace('\\', "/");
    let (root, _) = split_root(&from)?;
    Some(format!("{root}/{spec}"))
}

/// A hivatkozó fájl projektjében a sablon teljes útja (a gyökér mappa fölötti résszel), ha létezik.
pub(super) fn existing_file(spec: &str, from: &str) -> Option<std::path::PathBuf> {
    let from = from.replace('\\', "/");
    let rel = template_file(spec, &from)?;
    let (root, name) = split_root(&from)?;
    let prefix = &from[..from.len() - name.len() - root.len() - 1];
    let path = std::path::PathBuf::from(format!("{prefix}{rel}"));
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_relative_to_the_template_root() {
        assert_eq!(
            view_name("/p/templates/blog/show.html.twig"),
            "blog/show.html.twig"
        );
        assert_eq!(view_name("resources/views/a.twig"), "a.twig");
        assert_eq!(view_name("x/page.twig"), "page.twig");
        assert_eq!(
            template_file("/base.html.twig", "app/templates/blog/show.html.twig").as_deref(),
            Some("templates/base.html.twig")
        );
        assert_eq!(template_file("@Admin/x.twig", "templates/a.twig"), None);
        assert_eq!(template_file("x.twig", "a.twig"), None);
    }
}
