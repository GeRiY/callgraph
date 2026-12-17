//! A helyi PHP futtatókörnyezet belső függvényei; a referencia `function_exists()`-t használ.
//! Generálás: `php -r '$f = array_values(array_filter(get_defined_functions()["internal"], fn($n) => !str_contains($n, "\\"))); sort($f, SORT_STRING); echo implode("\n", $f);' > /tmp/native_php_functions.txt`.

use std::sync::OnceLock;

/// A lista: egy név soronként, rendezve, kisbetűvel (`native_functions.txt`, a fenti paranccsal generálva).
const NATIVE_FUNCTIONS_TXT: &str = include_str!("native_functions.txt");

/// A rendezett névlista (első használatkor egyszer felbontva).
fn native_functions() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| {
        NATIVE_FUNCTIONS_TXT
            .lines()
            .filter(|l| !l.is_empty())
            .collect()
    })
}

/// A PHP-függvény natív-e a referencia `isNativePhp()` döntése szerint.
#[allow(dead_code)]
pub(crate) fn is_native_php(name: &str) -> bool {
    // a PHP function_exists() kis-nagybetűtől független; a lista kisbetűs
    !name.contains('\\')
        && native_functions()
            .binary_search(&name.to_ascii_lowercase().as_str())
            .is_ok()
}

#[cfg(test)]
mod tests {
    use super::is_native_php;

    #[test]
    fn matches_native_and_non_native_names() {
        for name in ["strlen", "array_map", "json_encode", "in_array"] {
            assert!(is_native_php(name), "{name} should be native");
        }
        for name in ["route", "view", "__", "collect"] {
            assert!(!is_native_php(name), "{name} should not be native");
        }
        assert!(!is_native_php("json\\encode"));
    }

    #[test]
    fn case_insensitive_like_function_exists() {
        assert!(is_native_php("StrLen"));
        assert!(is_native_php("Array_Map"));
    }

    #[test]
    fn the_list_file_is_sorted_and_lowercase() {
        let list = super::native_functions();
        assert_eq!(list.len(), 2113);
        assert!(list.windows(2).all(|w| w[0] < w[1]));
        assert!(list.iter().all(|n| *n == n.to_ascii_lowercase()));
    }
}
