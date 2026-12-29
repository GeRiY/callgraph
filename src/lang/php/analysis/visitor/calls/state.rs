use super::super::context::AnonFrames;
use super::docs::ClassDocs;
use super::elements::Elem;
use super::loops::Shape;
use super::narrow::{Fact, NarrowFrame};
use super::vars::{BranchFrame, ScopeSave};
use crate::lang::php::{
    analysis::{NameResolver, type_tracker::TypeMap},
    categorize::{CallInfo, CategoryChain},
    framework::{FrameworkStrategy, GenericStrategy},
};
use crate::model::{Call, ClosureMeta, LoopFact, Method};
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
    /// A kollekciót tartó helyi változók elem-típusa (`$songs = $repo->getMany()`), metódusonként.
    pub(super) elem_vars: HashMap<String, Elem>,
    /// A callback-closure-ök (kezdő offset) első paraméterének eleme, a belépésig.
    pub(super) callback_elements: HashMap<u32, Elem>,
    /// Metódushívás / függvény eredményét tartó helyi változók: `$változó` → késleltetett visszatérési lánc
    /// (`App\Svc::make`), amelyet az index old fel. A rajtuk hívott metódus `Call::from`-ja kapja.
    pub(super) return_vars: HashMap<String, String>,
    /// A `use function Ns\f;` importok: kisbetűs álnév → teljes név.
    pub(super) fn_imports: HashMap<String, String>,
    /// Az értéket kapott változók (paraméter, értékadás) — az elágazás utáni egyeztetéshez.
    pub(super) assigned: HashSet<String>,
    /// Az `int` / `string` típusú paraméterek (a `find($id)` egy modellt ad, a `find($ids)` nem biztos).
    pub(super) scalars: HashSet<String>,
    /// A nyitott elágazások / ciklusok (a legbelső a végén).
    pub(super) branches: Vec<BranchFrame>,
    /// A closure-ök belépése előtti változó-állapot.
    pub(super) scopes: Vec<ScopeSave>,
    /// Az élő szűkítési keretek (blokkok és `instanceof`-ágak; a legbelső a végén).
    pub(super) narrows: Vec<NarrowFrame>,
    /// Ág-utasítás kezdő offsete → a belépéskor érvényes szűkítés.
    pub(super) pending_narrows: HashMap<u32, Vec<Fact>>,
    /// `match (true)` kar-kifejezés (kezdő, vég offset) → a belépéskor érvényes szűkítés.
    pub(super) pending_arm_narrows: HashMap<(u32, u32), Vec<Fact>>,
    /// Closure kezdő offsete → az első paraméterének építő-lánca, a belépésig.
    pub(super) builder_params: HashMap<u32, String>,
    /// A megnyitott closure-csomópontok keretei (a legbelső a végén): a belépés előtti hívó.
    pub(super) closure_frames: Vec<Option<String>>,
    /// Az egy sorra eső azonos nevű closure-ök száma (a `{closure@14:2}` utótaghoz): teljes alapnév → darab.
    pub(super) closure_counts: HashMap<String, u32>,
    /// A closure-csomópontok (a `Method`-bejegyzés és a többletadata), a belépés sorrendjében.
    pub(super) closure_nodes: Vec<(Method, ClosureMeta)>,
    /// A closure-t a befoglaló metódusával / closure-jével összekötő él (`kind` = `closure`), a kategorizálás után fűzzük a hívásokhoz.
    pub(super) closure_edges: Vec<Call>,
    /// Hívás-argumentumként átadott closure kezdő offsete → (a hívás címkéje, Pest-szerep).
    pub(super) closure_labels: HashMap<u32, (String, Option<&'static str>)>,
    /// Tesztfájl: a `test()` / `it()` / `describe()` closure-ei Pest-csomópontok.
    pub(super) pest: bool,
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
    /// A lánc a modellek után mást ad tovább (`pluck`, `map`, `find(..)->comments()`): a gyökér-osztály nem elem.
    pub(super) changed: bool,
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
            elem_vars: HashMap::new(),
            callback_elements: HashMap::new(),
            return_vars: HashMap::new(),
            fn_imports: HashMap::new(),
            assigned: HashSet::new(),
            scalars: HashSet::new(),
            branches: Vec::new(),
            scopes: Vec::new(),
            narrows: Vec::new(),
            pending_narrows: HashMap::new(),
            pending_arm_narrows: HashMap::new(),
            builder_params: HashMap::new(),
            closure_frames: Vec::new(),
            closure_counts: HashMap::new(),
            closure_nodes: Vec::new(),
            closure_edges: Vec::new(),
            closure_labels: HashMap::new(),
            pest: false,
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
