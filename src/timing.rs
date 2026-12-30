//! Static timing analysis over the mapped netlist.
use crate::arch::delay;
use crate::map::*;

pub struct Graph {
    /// Cells in combinational topological order
    pub order: Vec<u32>,
    /// First connection index of each cell; pin `p` of cell `c` is `at[c] + p`
    pub at: Vec<u32>,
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

impl Graph {
    pub fn new(nl: &Netlist) -> Graph {
        let mut at = vec![0];
        for c in &nl.cells {
            at.push(at.last().unwrap() + c.ins.len() as u32);
        }
        let mut wait: Vec<u32> = nl
            .cells
            .iter()
            .map(|c| {
                let from = |s: &&Src| matches!(s, Src::Net(n) if comb(&nl.cells[nl.driver[*n as usize].0 as usize]));
                c.ins.iter().filter(from).count() as u32
            })
            .collect();
        let mut order: Vec<u32> = vec![];
        // Registers and inputs start paths; everything else waits for its fanins
        let mut done = vec![false; wait.len()];
        for (i, c) in nl.cells.iter().enumerate() {
            if !comb(c) || wait[i] == 0 {
                order.push(i as u32);
                done[i] = true;
            }
        }
        let mut k = 0;
        while k < order.len() {
            let c = &nl.cells[order[k] as usize];
            k += 1;
            if !comb(c) {
                continue;
            }
            for &(s, _) in &nl.sinks[c.out as usize] {
                wait[s as usize] -= 1;
                if wait[s as usize] == 0 && !done[s as usize] {
                    done[s as usize] = true;
                    order.push(s);
                }
            }
        }
        debug_assert_eq!(order.len(), nl.cells.len());
        Graph { order, at }
    }

    pub fn analyse(&self, nl: &Netlist, wire: &[f32]) -> Report {
        let n = nl.cells.len();
        let mut arr = vec![0f32; n];
        let launch = |c: &Cell| match c.kind {
            Kind::Logic { ff: true, .. } => delay::CLK_Q,
            Kind::Ram { .. } => delay::RAM_CLK_Q,
            _ => 0.0,
        };
        let through = |c: &Cell| match c.kind {
            Kind::Logic { ff: true, .. } => delay::LUT + delay::SETUP,
            Kind::Logic { .. } => delay::LUT,
            Kind::Ram { .. } => delay::RAM_SETUP,
            _ => 0.0,
        };
        let src = |s: &Src| match s {
            Src::Net(n) => Some(nl.driver[*n as usize].0 as usize),
            _ => None,
        };
        let latest = |i: usize, arr: &[f32]| {
            let c = &nl.cells[i];
            let mut m = (0f32, usize::MAX);
            for (p, s) in c.ins.iter().enumerate() {
                if let Some(d) = src(s) {
                    let t = arr[d] + wire[self.at[i] as usize + p];
                    if t > m.0 || m.1 == usize::MAX {
                        m = (t, d);
                    }
                }
            }
            (m.0 + through(c), m.1)
        };
        for &i in &self.order {
            let c = &nl.cells[i as usize];
            arr[i as usize] = if comb(c) { latest(i as usize, &arr).0 } else { launch(c) };
        }
        let mut worst = (0.05f32, usize::MAX);
        for i in 0..n {
            if !comb(&nl.cells[i]) {
                let t = latest(i, &arr);
                if t.1 != usize::MAX && t.0 > worst.0 {
                    worst = (t.0, i);
                }
            }
        }
        let period = worst.0;
        let mut req = vec![period; n];
        let mut crit = vec![0f32; *self.at.last().unwrap() as usize];
        // Endpoints constrain first, then combinational cells in reverse order
        let ends = (0..n as u32).filter(|&i| !comb(&nl.cells[i as usize]));
        let inner = self.order.iter().rev().copied().filter(|&i| comb(&nl.cells[i as usize]));
        for i in ends.chain(inner).collect::<Vec<_>>() {
            let c = &nl.cells[i as usize];
            let r = if comb(c) { req[i as usize] } else { period } - through(c);
            for (p, s) in c.ins.iter().enumerate() {
                if let Some(d) = src(s) {
                    let k = self.at[i as usize] as usize + p;
                    let slack = r - wire[k] - arr[d];
                    crit[k] = (1.0 - slack / period).clamp(0.0, 1.0);
                    req[d] = req[d].min(r - wire[k]);
                }
            }
        }
        let mut path = vec![];
        if worst.1 != usize::MAX {
            path.push((worst.1 as u32, period));
            let mut i = worst.1;
            loop {
                let d = latest(i, &arr).1;
                if d == usize::MAX {
                    break;
                }
                path.push((d as u32, arr[d]));
                if !comb(&nl.cells[d]) {
                    break;
                }
                i = d;
            }
            path.reverse();
        }
        Report { period, crit, path }
    }
}
