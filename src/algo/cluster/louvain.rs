//! Louvain-közösségkeresés egész súlyú, irányítatlan gráfon. Minden lépés egész aritmetika (a modularitás-nyereség
//! `2m`-mel szorzott alakja `i128`-ban), a csomópontok rögzített sorrendben (a sorszámuk szerint) mozognak, döntetlennél
//! a csomópont marad, különben a legkisebb közösség-szám nyer: a kimenet minden platformon bitre azonos.

use std::collections::BTreeMap;

/// Szomszédsági lista: `adj[v]` a `v` szomszédai (szomszéd, súly), a szomszéd szerint rendezve, önhurok nélkül,
/// szimmetrikusan (az `u–v` él mindkét listában szerepel).
pub(super) type Adjacency = Vec<Vec<(usize, u64)>>;

/// A szintek legnagyobb száma (a gyakorlatban 3–5 kell).
const MAX_LEVELS: usize = 16;
/// Egy szinten a helyi mozgatás köreinek legnagyobb száma.
const MAX_PASSES: usize = 32;

/// Egy szint: az összevont gráf és a csomópontok belső (önhurok-) súlya.
struct Level {
    adj: Adjacency,
    inner: Vec<u64>,
}

/// A csomópontok közössége (`0..k`, az első előfordulás sorrendjében számozva). Él nélküli csomópont a saját,
/// egyelemű közösségében marad.
pub(super) fn communities(adj: &[Vec<(usize, u64)>]) -> Vec<usize> {
    let count = adj.len();
    let mut membership: Vec<usize> = (0..count).collect();
    let mut level = Level {
        adj: adj.to_vec(),
        inner: vec![0; count],
    };
    for _ in 0..MAX_LEVELS {
        let (moved, local) = level.local_moves();
        if !moved {
            break;
        }
        let (labels, size) = renumber(&local);
        for member in &mut membership {
            *member = labels[*member];
        }
        level = level.aggregate(&labels, size);
    }
    renumber(&membership).0
}

/// A címkék átszámozása `0..k`-ra az első előfordulás sorrendjében; (új címkék, k).
fn renumber(labels: &[usize]) -> (Vec<usize>, usize) {
    let mut seen: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(labels.len());
    for &label in labels {
        let next = seen.len();
        out.push(*seen.entry(label).or_insert(next));
    }
    (out, seen.len())
}

impl Level {
    /// A csomópontok súlyozott foka: a belső súly kétszer, plusz a kifelé menő élek.
    fn degrees(&self) -> Vec<i128> {
        self.adj
            .iter()
            .zip(&self.inner)
            .map(|(edges, inner)| {
                2 * i128::from(*inner) + edges.iter().map(|(_, w)| i128::from(*w)).sum::<i128>()
            })
            .collect()
    }

    /// A helyi mozgatás: minden csomópont a legnagyobb modularitás-nyereségű szomszéd-közösségbe lép, amíg van
    /// javulás. (történt-e mozgás, a csomópontok közössége).
    fn local_moves(&self) -> (bool, Vec<usize>) {
        let count = self.adj.len();
        let degree = self.degrees();
        let two_m: i128 = degree.iter().sum();
        let mut community: Vec<usize> = (0..count).collect();
        if two_m == 0 {
            return (false, community);
        }
        let mut total = degree.clone();
        let mut weight_to: Vec<i128> = vec![0; count];
        let mut touched: Vec<usize> = Vec::new();
        let mut moved_any = false;
        for _ in 0..MAX_PASSES {
            let mut moved = false;
            for (node, edges) in self.adj.iter().enumerate() {
                let own = community[node];
                touched.clear();
                for &(next, weight) in edges {
                    let target = community[next];
                    if weight_to[target] == 0 {
                        touched.push(target);
                    }
                    weight_to[target] += i128::from(weight);
                }
                total[own] -= degree[node];
                // a nyereség `2m`-szerese: `k_i,C · 2m − Σtot(C) · k_i`
                let gain = |target: usize, weight_to: &[i128], total: &[i128]| {
                    weight_to[target] * two_m - total[target] * degree[node]
                };
                let stay = gain(own, &weight_to, &total);
                let mut best = own;
                let mut best_gain = stay;
                for &target in &touched {
                    if target == own {
                        continue;
                    }
                    let value = gain(target, &weight_to, &total);
                    let better =
                        value > best_gain || (value == best_gain && best != own && target < best);
                    if better {
                        best = target;
                        best_gain = value;
                    }
                }
                total[best] += degree[node];
                if best != own {
                    community[node] = best;
                    moved = true;
                }
                for &target in &touched {
                    weight_to[target] = 0;
                }
            }
            if !moved {
                break;
            }
            moved_any = true;
        }
        (moved_any, community)
    }

    /// Az összevont gráf: egy közösség egy csomópont; a közösségen belüli élek a belső súlyba kerülnek.
    fn aggregate(&self, labels: &[usize], size: usize) -> Level {
        let mut inner = vec![0u64; size];
        let mut links: Vec<BTreeMap<usize, u64>> = vec![BTreeMap::new(); size];
        for (node, edges) in self.adj.iter().enumerate() {
            let from = labels[node];
            inner[from] += self.inner[node];
            for &(next, weight) in edges {
                // minden él kétszer szerepel: csak egyszer számít
                if next < node {
                    continue;
                }
                let to = labels[next];
                if from == to {
                    inner[from] += weight;
                } else {
                    *links[from].entry(to).or_default() += weight;
                    *links[to].entry(from).or_default() += weight;
                }
            }
        }
        Level {
            adj: links
                .into_iter()
                .map(|map| map.into_iter().collect())
                .collect(),
            inner,
        }
    }
}
