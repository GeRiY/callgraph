//! Generics-lite: egy PHP osztály / interfész / trait `@template` tagjai és a szülőknek adott konkrét argumentumok.
//! A nevek a forrás szövege szerint állnak; a feloldás az indexé (`ReturnTable`), ahol minden osztály ismert.

use serde::{Deserialize, Serialize};

/// Egy típus generikus adatai (csak ha van mit tárolni).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GenericMeta {
    /// Az osztály neve (ahogy a `Container`-ben).
    pub container: String,
    /// `@template T` nevek, sorrendben.
    pub templates: Vec<String>,
    /// `@extends Base<X>` / `@implements I<X>` / `@use Tr<X>`: (szülő, argumentumok).
    pub bindings: Vec<(String, Vec<String>)>,
    /// A sablont visszaadó metódusok.
    pub returns: Vec<TemplateReturn>,
    /// A saját `@return`-nel dokumentált metódusok (csak ős / interfész / trait mellett): az ilyen nem örökli az ős
    /// docblockját.
    pub documented: Vec<String>,
}

/// Egy `@return T` metódus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateReturn {
    pub method: String,
    pub template: String,
    /// `@param class-string<T> $c` metódus-sablon: a `$c` paraméter sorszáma; osztály-sablonnál `None`.
    pub class_param: Option<u32>,
}
