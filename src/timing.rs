//! Static timing analysis over the mapped netlist.
use crate::arch::delay;
use crate::map::*;

const NONE: u32 = u32::MAX;

/// Timing points: `i` is the output of cell `i`, and `n + i` its carry out.
pub struct Graph {
    order: Vec<u32>,
    /// First connection index of each cell; pin `p` of cell `c` is `at[c] + p`
    pub at: Vec<u32>,
    /// Cell whose carry feeds each cell
    below: Vec<u32>,
}

#[derive(Clone, Default)]
pub struct Report {
    pub period: f32,
    /// Criticality of each connection in 0..=1
    pub crit: Vec<f32>,
    /// Cells along the slowest path with the arrival time at each output
    pub path: Vec<(u32, f32)>,
}

fn comb(c: &Cell) -> bool {
    matches!(c.kind, Kind::Logic { ff: false, .. })
}
fn chained(c: &Cell) -> bool {
    matches!(c.kind, Kind::Logic { carry: Some(_), .. })
}

impl Graph {
    pub fn new(nl: &Netlist) -> Graph {
        let n = nl.cells.len();
        let mut at = vec![0];
        for c in &nl.cells {
            at.push(at.last().unwrap() + c.ins.len() as u32);
        }
        let (mut below, mut above) = (vec![NONE; n], vec![NONE; n]);
        for w in nl.chains.iter().flat_map(|c| c.windows(2)) {
            below[w[1] as usize] = w[0];
            above[w[0] as usize] = w[1];
        }
        // Points that wait for others: combinational outputs and all carries
        let live = |p: usize| if p < n { comb(&nl.cells[p]) } else { chained(&nl.cells[p - n]) };
        let mut wait = vec![0u32; 2 * n];
        for (p, w) in wait.iter_mut().enumerate().filter(|x| live(x.0)) {
            let c = p % n;
            let slow = |s: &&Src| matches!(s, Src::Net(k) if comb(&nl.cells[nl.driver[*k as usize].0 as usize]));
            *w = nl.cells[c].ins.iter().filter(slow).count() as u32 + (below[c] != NONE) as u32;
        }
        let mut order: Vec<u32> = (0..2 * n as u32)
            .filter(|&p| if live(p as usize) { wait[p as usize] == 0 } else { (p as usize) < n })
            .collect();
        let mut k = 0;
        while k < order.len() {
            let p = order[k] as usize;
            k += 1;
            if !live(p) {
                continue;
            }
            let users: Vec<u32> = if p < n {
                nl.sinks[nl.cells[p].out as usize].iter().map(|s| s.0).collect()
            } else {
                above.get(p - n).copied().filter(|&c| c != NONE).into_iter().collect()
            };
            for c in users {
                for q in [c as usize, c as usize + n] {
                    if live(q) {
                        wait[q] -= 1;
                        if wait[q] == 0 {
                            order.push(q as u32);
                        }
                    }
                }
            }
        }
        debug_assert_eq!(order.len(), n + nl.cells.iter().filter(|c| chained(c)).count());
        Graph { order, at, below }
    }

    pub fn analyse(&self, nl: &Netlist, wire: &[f32]) -> Report {
        let n = nl.cells.len();
        // Delay from a cell's pins, and from its carry in, to a point
        let steps = |p: usize| {
            let c = &nl.cells[p % n];
            if p >= n {
                return (delay::LUT + delay::CARRY_IN, delay::CARRY);
            }
            let (setup, carry) = match c.kind {
                Kind::Logic { ff, .. } => (if ff { delay::SETUP } else { 0.0 }, delay::CARRY_OUT),
                Kind::Ram { .. } => return (delay::RAM_SETUP, 0.0),
                _ => return (0.0, 0.0),
            };
            (delay::LUT + setup + if chained(c) { carry } else { 0.0 }, carry + setup)
        };
        let src = |s: &Src| match s {
            Src::Net(k) => Some(nl.driver[*k as usize].0 as usize),
            _ => None,
        };
        // Latest arrival at a point and the point it came from
        let latest = |p: usize, arr: &[f32]| {
            let i = p % n;
            let (pins, carry) = steps(p);
            let mut m = (0f32, usize::MAX);
            for (k, s) in nl.cells[i].ins.iter().enumerate() {
                if let Some(d) = src(s) {
                    let t = arr[d] + wire[self.at[i] as usize + k] + pins;
                    if t > m.0 || m.1 == usize::MAX {
                        m = (t, d);
                    }
                }
            }
            if self.below[i] != NONE {
                let d = n + self.below[i] as usize;
                let t = arr[d] + carry;
                if t > m.0 || m.1 == usize::MAX {
                    m = (t, d);
                }
            }
            if m.1 == usize::MAX { (pins, m.1) } else { m }
        };
        let mut arr = vec![0f32; 2 * n];
        for &p in &self.order {
            let p = p as usize;
            arr[p] = match nl.cells[p % n].kind {
                Kind::Logic { ff: true, .. } if p < n => delay::CLK_Q,
                Kind::Ram { .. } => delay::RAM_CLK_Q,
                Kind::In | Kind::Out => 0.0,
                _ => latest(p, &arr).0,
            };
        }
        let ends = || (0..n).filter(|&i| !comb(&nl.cells[i]));
        let mut worst = (0.05f32, usize::MAX);
        for i in ends() {
            let t = latest(i, &arr);
            if t.1 != usize::MAX && t.0 > worst.0 {
                worst = (t.0, i);
            }
        }
        let period = worst.0;
        let mut req = vec![period; 2 * n];
        let mut crit = vec![0f32; *self.at.last().unwrap() as usize];
        // Endpoints constrain first, then everything else in reverse order
        let inner = self.order.iter().rev().map(|&p| p as usize).filter(|&p| p >= n || comb(&nl.cells[p]));
        for p in ends().chain(inner) {
            let i = p % n;
            let r = if p < n && !comb(&nl.cells[i]) { period } else { req[p] };
            let (pins, carry) = steps(p);
            for (k, s) in nl.cells[i].ins.iter().enumerate() {
                if let Some(d) = src(s) {
                    let k = self.at[i] as usize + k;
                    let slack = r - pins - wire[k] - arr[d];
                    crit[k] = crit[k].max((1.0 - slack / period).clamp(0.0, 1.0));
                    req[d] = req[d].min(r - pins - wire[k]);
                }
            }
            if self.below[i] != NONE {
                let d = n + self.below[i] as usize;
                req[d] = req[d].min(r - carry);
            }
        }
        let mut path = vec![];
        if worst.1 != usize::MAX {
            path.push((worst.1 as u32, period));
            let mut p = worst.1;
            loop {
                let d = latest(p, &arr).1;
                if d == usize::MAX {
                    break;
                }
                // Report where a chain is entered, not every bit it crosses
                if p >= n && d >= n {
                    path.pop();
                }
                path.push(((d % n) as u32, arr[d]));
                if d < n && !comb(&nl.cells[d]) {
                    break;
                }
                p = d;
            }
            path.reverse();
        }
        Report { period, crit, path }
    }
}
