//! Ciklus-tények (N+1): a fájl ciklusai a sortartományukkal és a ciklusváltozón át látszó lusta betöltésekkel.
//! A nyelvi frontend gyűjti (ma csak a PHP); a `flow` formátum és a hívásgráf (`algo::graph`) olvassa. A gráf
//! JSON-jába nem kerül (mint a `facts`), a pack rekordjába igen.

use serde::{Deserialize, Serialize};

use super::Call;

/// Egy ciklus a `caller` metódusban: `foreach` / `for` / `while` / `do`, vagy kollekció-callback (`each`, `map`…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopFact {
    pub container: Option<String>,
    pub caller: Option<String>,
    /// A ciklus első és utolsó sora (callbacknél a closure-é).
    pub line: u32,
    pub end_line: u32,
    /// `foreach`, `for`, `while`, `do`, vagy a callback metódusa (`each`, `map`, `array_map`).
    pub kind: String,
    /// A bejárt kifejezés szövege röviden (`Customer::all()`); `for` / `while` / `do` esetén nincs.
    #[serde(default)]
    pub source: Option<String>,
    /// A ciklusváltozón át elért relációk (lusta betöltés-jelöltek).
    #[serde(default)]
    pub lazy: Vec<LazyRead>,
    /// Bizonytalan ciklus: egy ismeretlen metódus closure-argumentuma, amelynek paramétere sorként viselkedik
    /// (`->column(fn ($row) => …)`) — a metódus talán soronként hívja. A kimeneten `?` (`×loop?`, `query?`).
    #[serde(default)]
    pub unsure: bool,
}

impl LoopFact {
    /// A hívás a ciklus sortartományában áll, ugyanabban a metódusban (vagy annak closure-jában: a closure hívásai a
    /// closure saját nevén állnak, de a ciklus a befoglaló metódusé).
    pub fn holds(&self, call: &Call) -> bool {
        self.container == call.container
            && (self.caller == call.caller
                || super::within_caller(call.caller.as_deref(), self.caller.as_deref()))
            && (self.line..=self.end_line).contains(&call.line)
    }
}

/// A ciklusbeli hívás (`Call::in_loop`) csak bizonytalan ciklusban áll-e: van őt tartalmazó ciklus-tény, és mind
/// bizonytalan (`LoopFact::unsure`). Egy biztos ciklus (`foreach`, `each`) törzsében a hívás biztosan ismétlődik.
pub fn loop_guess(loops: &[LoopFact], call: &Call) -> bool {
    if !call.in_loop {
        return false;
    }
    let mut held = false;
    for fact in loops.iter().filter(|fact| fact.holds(call)) {
        if !fact.unsure {
            return false;
        }
        held = true;
    }
    held
}

/// Egy reláció elérése a ciklusváltozón: tulajdonságként (`$order->customer->name`: lusta betöltés, ha a forrás
/// nem töltötte elő `with(..)`-szel) vagy metódusként, lekérdezéssel zárva (`$customer->orders()->count()`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LazyRead {
    pub line: u32,
    /// A reláció neve (`customer`).
    pub name: String,
    /// A ciklus elemének osztálya (a forrás-lekérdezés gyökér-osztálya, feloldva), ha látszik.
    #[serde(default)]
    pub class: Option<String>,
    /// A kifejezés szövege a kimenethez (`$order->customer`, `$customer->orders()->count()`).
    pub text: String,
    /// Metódus-alak (`->orders()->count()`); hamis: tulajdonság-alak.
    #[serde(default)]
    pub call: bool,
}
