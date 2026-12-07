//! Erősen összefüggő komponensek (iteratív Tarjan — mély láncnál sem fogy el a hívási verem) és egy tanú-kör:
//! a komponens egy csomópontján át záródó legrövidebb kör.

use std::collections::VecDeque;

/// Szomszédsági lista: `adj[v]` a `v`-ből induló élek célja.
pub(crate) type Adjacency = Vec<Vec<usize>>;

/// A legalább két csomópontos komponensek (az önhurok nem számít): minden komponens rendezett, a lista méret
/// szerint csökkenő, azonos méretnél a legkisebb tag szerint.
pub(crate) fn components(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let count = adj.len();
    let mut index = vec![usize::MAX; count];
    let mut low = vec![0usize; count];
    let mut on_stack = vec![false; count];
    let mut stack: Vec<usize> = Vec::new();
    let mut found: Vec<Vec<usize>> = Vec::new();
    let mut counter = 0usize;
    for root in 0..count {
        if index[root] != usize::MAX {
            continue;
        }
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        stack.push(root);
        on_stack[root] = true;
        // (csomópont, a következő feldolgozandó él sorszáma)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(frame) = work.last_mut() {
            let node = frame.0;
            if let Some(&next) = adj[node].get(frame.1) {
                frame.1 += 1;
                if index[next] == usize::MAX {
                    index[next] = counter;
                    low[next] = counter;
                    counter += 1;
                    stack.push(next);
                    on_stack[next] = true;
                    work.push((next, 0));
                } else if on_stack[next] {
                    low[node] = low[node].min(index[next]);
                }
                continue;
            }
            work.pop();
            if low[node] == index[node] {
                let mut members = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    members.push(member);
                    if member == node {
                        break;
                    }
                }
                if members.len() > 1 {
                    members.sort_unstable();
                    found.push(members);
                }
            }
            if let Some(parent) = work.last() {
                low[parent.0] = low[parent.0].min(low[node]);
            }
        }
    }
    found.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    found
}

/// Ennyi tagból próbálkozik a tanú-kör keresése (a legrövidebb nyer).
const START_CANDIDATES: usize = 16;

/// Ennyi csomópontig keresünk mindent érintő kört.
const FULL_LIMIT: usize = 6;
/// A mélységi keresés lépés-kerete.
const STEP_CAP: usize = 5_000;

/// Mélységi keresés a `path` folytatására úgy, hogy az összes tagot érintse és az elsőbe záródjon.
fn extend(adj: &[Vec<usize>], members: &[usize], path: &mut Vec<usize>, steps: &mut usize) -> bool {
    *steps += 1;
    if *steps > STEP_CAP {
        return false;
    }
    let Some(&last) = path.last() else {
        return false;
    };
    if path.len() == members.len() {
        return adj[last].contains(&path[0]);
    }
    for &next in &adj[last] {
        if members.contains(&next) && !path.contains(&next) {
            path.push(next);
            if extend(adj, members, path, steps) {
                return true;
            }
            path.pop();
        }
    }
    false
}

/// A kör elforgatása úgy, hogy a `key` szerint legkisebb tagjával kezdődjön: a kiírás így platformtól és
/// bejárási sorrendtől független (a kör iránya nem változik).
pub(crate) fn rotate_to_min<K: Ord>(cycle: &mut [usize], key: impl Fn(usize) -> K) {
    if let Some(start) = (0..cycle.len()).min_by_key(|&i| key(cycle[i])) {
        cycle.rotate_left(start);
    }
}

/// Egy tanú-kör a komponensben: a csomópontok sorrendben, a záró él (az utolsóból az elsőbe) nincs megismételve.
/// Üres, ha a `members` nem tartalmaz kört (nem komponens).
pub(crate) fn witness(adj: &[Vec<usize>], members: &[usize]) -> Vec<usize> {
    // kis komponensnél a minden csomópontot érintő kör (Hamilton) szemléletesebb, mint a legrövidebb
    if (3..=FULL_LIMIT).contains(&members.len()) {
        let mut path = vec![members[0]];
        let mut steps = 0;
        if extend(adj, members, &mut path, &mut steps) {
            return path;
        }
    }
    let mut inside = vec![false; adj.len()];
    for &member in members {
        inside[member] = true;
    }
    let mut best: Vec<usize> = Vec::new();
    for &start in members.iter().take(START_CANDIDATES) {
        let cycle = shortest_cycle(adj, &inside, start);
        if !cycle.is_empty() && (best.is_empty() || cycle.len() < best.len()) {
            best = cycle;
        }
    }
    best
}

/// A `start`-on át záródó legrövidebb kör a komponensen belül (szélességi bejárás); üres, ha nincs.
fn shortest_cycle(adj: &[Vec<usize>], inside: &[bool], start: usize) -> Vec<usize> {
    let mut parent = vec![usize::MAX; adj.len()];
    let mut queue = VecDeque::from([start]);
    parent[start] = start;
    while let Some(node) = queue.pop_front() {
        for &next in &adj[node] {
            if !inside[next] {
                continue;
            }
            if next == start {
                if node == start {
                    continue;
                }
                let mut cycle = vec![node];
                let mut at = node;
                while at != start {
                    at = parent[at];
                    cycle.push(at);
                }
                cycle.reverse();
                return cycle;
            }
            if parent[next] == usize::MAX {
                parent[next] = node;
                queue.push_back(next);
            }
        }
    }
    Vec::new()
}
