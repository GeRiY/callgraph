//! Adatfolyam-tény (`flows`): egy kérés-kulcs egy metóduson belül hova kerül (modell-tulajdonság, ORM-tömbkulcs).

use serde::{Deserialize, Serialize};

/// A forrás: egy kérés-kulcs, vagy a kérés-adat egésze (a kulcsok a lekérdezéskor, a validációs szabályokból derülnek ki).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowSource {
    Key(String),
    All {
        /// A FormRequest rövid neve (a kérés-paraméter típusa), ha nem a sima `Request`.
        form: Option<String>,
        /// `validated()` / `safe()`: csak a validált kulcsok; különben (`all()`) bármi jöhet.
        validated: bool,
        /// A kizárt / felülírt kulcsok.
        except: Vec<String>,
    },
}

/// Egy `forrás → nyelő` él.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowFact {
    pub container: Option<String>,
    pub caller: String,
    /// A forrás-kifejezés sora, rövidített szövege, és a nyelő sora.
    pub line: u32,
    pub text: String,
    pub to: u32,
    pub src: FlowSource,
    /// A nyelő fogadója a kiíráshoz (`$order`, `Order`, `items()`).
    pub on: String,
    /// A fogadó osztálya (vagy `table:x` a `DB::table('x')` láncnál); `None`: ismeretlen.
    pub ty: Option<String>,
    /// Az ORM-metódus neve; üres: tulajdonság-írás.
    pub via: String,
    /// A cél-mező; üres: a kérés-adat egésze (`create($request->validated())`).
    pub prop: String,
    /// Feltételes ág / ciklus / újra értékadott változó / átalakított érték.
    pub maybe: bool,
}
