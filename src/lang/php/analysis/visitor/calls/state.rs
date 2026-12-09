use super::super::context::AnonFrames;
use super::docs::ClassDocs;
use super::loops::Shape;
use crate::lang::php::{
    analysis::{NameResolver, type_tracker::TypeMap},
    categorize::{CallInfo, CategoryChain},
    framework::{FrameworkStrategy, GenericStrategy},
};
use crate::model::{Call, LoopFact};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub(super) struct State {
    pub(super) container: Option<String>,
    pub(super) caller: Option<String>,
    pub(super) closure_depth: usize,
    pub(super) anon: AnonFrames,
    pub(super) resolver: NameResolver,
    pub(super) tracker: TypeMap,
    pub(super) imports: HashSet<String>,
    pub(super) framework: Rc<dyn FrameworkStrategy>,
    pub(super) chain: CategoryChain,
    pub(super) calls: Vec<Call>,
    /// A függvény hívható változói (`Closure` / `callable` paraméter, closure-literál értékadás): a `$var()` nem dinamikus.
    pub(super) callables: HashSet<String>,
    /// Az aktuális osztály docblock-adatai (`@mixin`, `@method`, visszatérési típusok).
    pub(super) docs: ClassDocs,
    /// A fájl osztályainak `@property`-vel deklarált property-típusai: `kisbetűs\osztály::név` → feloldott osztály.
    pub(super) class_props: HashMap<String, String>,
    /// A closure / nyíl-függvény belépésekor elfedett paraméter-típusok (kilépéskor visszaállnak).
    pub(super) shadowed: Vec<Vec<(String, Option<String>)>>,
    /// A függvény-deklaráció belépése előtti állapot: a hívó, a típusok és a hívható változók.
    pub(super) fn_frames: Vec<FnFrame>,
    /// Csak kérésre (`receiver_types`) gyűlik: a tulajdonság-hozzáférés kezdő offsete → a fogadó feloldott osztálya.
    pub(super) property_receivers: Option<HashMap<u32, String>>,
    /// Az élő ciklus-keretek (a legbelső a végén): `foreach` / `for` / `while` / `do` és a kollekció-callbackek.
    pub(super) loop_frames: Vec<LoopFrame>,
    /// A fájl ciklus-tényei a belépés sorrendjében (a `FileGraph::loops` forrása).
    pub(super) loops: Vec<LoopFact>,
    /// Lekérdezés eredményét tartó helyi változók (`$orders = Order::latest()->get()`), metódusonként.
    pub(super) query_vars: HashMap<String, QueryInfo>,
    /// A helyi változók alakja (lekérdezés-építő / kollekció / memóriabeli érték), `osztály\0metódus\0$változó`
    /// kulccsal (`Collector::shape_of`): a kollekción hívott `first` / `get` / `count` nem lekérdezés.
    pub(super) shapes: HashMap<String, Shape>,
    /// A reláción át típusos helyi változók (`foreach ($order->orderItems as $item)`): `$változó` → késleltetett
    /// lánc-típus (`App\Models\Order::*orderItems`), amelyet az index old fel a modell relációiból. Metódusonként.
    pub(super) relation_vars: HashMap<String, String>,
}

/// Egy lekérdezés-lánc (`Order::with('customer')->latest()->get()`) ismert adatai.
#[derive(Debug, Clone, Default)]
pub(super) struct QueryInfo {
    /// A lánc gyökér-osztálya feloldva (`App\Models\Order`).
    pub(super) class: Option<String>,
    /// Az előre betöltött relációk (`with('customer')`, `load('items.product')` első szegmense).
    pub(super) eager: Vec<String>,
    /// A `with(..)` argumentuma nem literál: bármi lehet előre betöltve.
    pub(super) eager_all: bool,
}

/// Egy élő ciklus: a törzs bájt-tartománya, a ciklusváltozó és a forrás-lekérdezés.
pub(super) struct LoopFrame {
    /// A keretet nyitó node tartománya (a kilépés ehhez párosít).
    pub(super) owner: (u32, u32),
    /// A törzs tartománya: csak az ebben álló hívás fut iterációnként (a fejléc nem).
    pub(super) body: (u32, u32),
    /// A ciklusváltozó (`$order`); `for` / `while` / `do` esetén nincs.
    pub(super) var: Option<String>,
    /// A forrás, ha látható lekérdezés.
    pub(super) query: Option<QueryInfo>,
    /// A keret ténye a `State::loops`-ban.
    pub(super) fact: usize,
}

impl State {
    /// Egy ciklus törzsében áll-e a forrás-offset.
    pub(super) fn in_loop(&self, offset: u32) -> bool {
        self.loop_frames
            .iter()
            .any(|frame| frame.body.0 <= offset && offset < frame.body.1)
    }
}

/// A függvény-deklaráció (`function f() {}`) belépése előtti kontextus.
pub(super) struct FnFrame {
    pub(super) caller: Option<String>,
    pub(super) tracker: TypeMap,
    pub(super) callables: HashSet<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            container: None,
            caller: None,
            closure_depth: 0,
            anon: AnonFrames::default(),
            resolver: NameResolver::default(),
            tracker: TypeMap::default(),
            imports: HashSet::new(),
            framework: Rc::new(GenericStrategy),
            chain: CategoryChain::with_defaults(),
            calls: Vec::new(),
            callables: HashSet::new(),
            docs: ClassDocs::default(),
            class_props: HashMap::new(),
            shadowed: Vec::new(),
            fn_frames: Vec::new(),
            property_receivers: None,
            loop_frames: Vec::new(),
            loops: Vec::new(),
            query_vars: HashMap::new(),
            shapes: HashMap::new(),
            relation_vars: HashMap::new(),
        }
    }
}

pub(super) fn categorize(call: &mut Call, state: &State) {
    let short = call
        .target
        .split("::")
        .next()
        .filter(|x| x.contains('\\') || x.chars().next().is_some_and(char::is_uppercase));
    let info = CallInfo {
        kind: &call.kind,
        target: &call.target,
        on: call.on.as_deref(),
        resolved: call.resolved.as_deref(),
        class_short_name: short,
        has_use_import: short.is_some_and(|x| state.imports.contains(x)),
        is_this: call.on.as_deref() == Some("this"),
        framework: state.framework.as_ref(),
    };
    call.category = state.chain.categorize(&info).into();
}
