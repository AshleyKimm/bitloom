//! A compact CDCL SAT solver: two watched literals, first-UIP learning,
//! activity-ordered decisions, phase saving and Luby restarts.
//! Literals are `var << 1 | negated`.

const UNSET: u8 = 2;
const NONE: u32 = u32::MAX;

#[derive(Default)]
pub struct Solver {
    clauses: Vec<Vec<u32>>,
    /// Clauses watching each literal, with a blocking literal to skip early
    watch: Vec<Vec<(u32, u32)>>,
    val: Vec<u8>,
    phase: Vec<u8>,
    level: Vec<u32>,
    reason: Vec<u32>,
    trail: Vec<u32>,
    marks: Vec<usize>,
    head: usize,
    activity: Vec<f64>,
    bump: f64,
    heap: Vec<u32>,
    place: Vec<u32>,
    seen: Vec<bool>,
    /// Variables that may be decided; see `focus`
    scope: Vec<bool>,
    broken: bool,
    pub conflicts: u64,
}

impl Solver {
    pub fn new() -> Self {
        Solver { bump: 1.0, ..Default::default() }
    }
    pub fn var(&mut self) -> u32 {
        let v = self.val.len() as u32;
        self.val.push(UNSET);
        self.phase.push(0);
        self.level.push(0);
        self.reason.push(NONE);
        self.activity.push(0.0);
        self.seen.push(false);
        self.scope.push(true);
        self.place.push(NONE);
        self.watch.push(vec![]);
        self.watch.push(vec![]);
        self.insert(v);
        v
    }
    /// 1 = true, 0 = false, 2 or 3 = unassigned
    fn value(&self, l: u32) -> u8 {
        self.val[(l >> 1) as usize] ^ (l & 1) as u8
    }
    /// Value of a variable in the model after `solve` returned true.
    pub fn model(&self, v: u32) -> bool {
        self.phase[v as usize] == 1
    }

    pub fn add(&mut self, c: &[u32]) {
        debug_assert!(self.marks.is_empty());
        let mut c = c.to_vec();
        c.sort_unstable();
        c.dedup();
        if c.windows(2).any(|w| w[0] ^ 1 == w[1]) || c.iter().any(|&l| self.value(l) == 1) {
            return;
        }
        c.retain(|&l| self.value(l) != 0);
        match c.len() {
            0 => self.broken = true,
            1 => {
                self.assign(c[0], NONE);
                self.broken |= self.propagate() != NONE;
            }
            _ => {
                self.attach(c);
            }
        }
    }
    fn attach(&mut self, c: Vec<u32>) -> u32 {
        let id = self.clauses.len() as u32;
        self.watch[c[0] as usize].push((id, c[1]));
        self.watch[c[1] as usize].push((id, c[0]));
        self.clauses.push(c);
        id
    }
    fn assign(&mut self, l: u32, why: u32) {
        let v = (l >> 1) as usize;
        self.val[v] = (l & 1 ^ 1) as u8;
        self.level[v] = self.marks.len() as u32;
        self.reason[v] = why;
        self.trail.push(l);
    }
    /// Returns a conflicting clause or `NONE`.
    fn propagate(&mut self) -> u32 {
        while self.head < self.trail.len() {
            let f = self.trail[self.head] ^ 1;
            self.head += 1;
            let mut ws = std::mem::take(&mut self.watch[f as usize]);
            let (mut i, mut j) = (0, 0);
            let mut bad = NONE;
            'next: while i < ws.len() {
                let (id, block) = ws[i];
                i += 1;
                if self.value(block) == 1 {
                    ws[j] = (id, block);
                    j += 1;
                    continue;
                }
                let c = &mut self.clauses[id as usize];
                if c[0] == f {
                    c.swap(0, 1);
                }
                let first = c[0];
                let val = |l: u32| self.val[(l >> 1) as usize] ^ (l & 1) as u8;
                if val(first) != 1 {
                    for k in 2..c.len() {
                        if val(c[k]) != 0 {
                            c.swap(1, k);
                            self.watch[c[1] as usize].push((id, first));
                            continue 'next;
                        }
                    }
                }
                ws[j] = (id, first);
                j += 1;
                match val(first) {
                    1 => {}
                    0 => {
                        bad = id;
                        while i < ws.len() {
                            ws[j] = ws[i];
                            i += 1;
                            j += 1;
                        }
                    }
                    _ => self.assign(first, id),
                }
            }
            ws.truncate(j);
            self.watch[f as usize] = ws;
            if bad != NONE {
                self.head = self.trail.len();
                return bad;
            }
        }
        NONE
    }
    fn backtrack(&mut self, to: u32) {
        if self.marks.len() as u32 <= to {
            return;
        }
        let at = self.marks[to as usize];
        for i in (at..self.trail.len()).rev() {
            let v = self.trail[i] >> 1;
            self.phase[v as usize] = self.val[v as usize];
            self.val[v as usize] = UNSET;
            if self.place[v as usize] == NONE && self.scope[v as usize] {
                self.insert(v);
            }
        }
        self.trail.truncate(at);
        self.marks.truncate(to as usize);
        self.head = at;
    }
    fn analyse(&mut self, mut why: u32) -> (Vec<u32>, u32) {
        let now = self.marks.len() as u32;
        let mut learnt = vec![0];
        let (mut open, mut at, mut skip) = (0, self.trail.len(), NONE);
        loop {
            for k in 0..self.clauses[why as usize].len() {
                let l = self.clauses[why as usize][k];
                let v = l >> 1;
                if l == skip || self.seen[v as usize] || self.level[v as usize] == 0 {
                    continue;
                }
                self.seen[v as usize] = true;
                self.heat(v);
                if self.level[v as usize] == now {
                    open += 1;
                } else {
                    learnt.push(l);
                }
            }
            loop {
                at -= 1;
                if self.seen[(self.trail[at] >> 1) as usize] {
                    break;
                }
            }
            let l = self.trail[at];
            open -= 1;
            if open == 0 {
                learnt[0] = l ^ 1;
                self.seen[(l >> 1) as usize] = false;
                break;
            }
            self.seen[(l >> 1) as usize] = false;
            skip = l;
            why = self.reason[(l >> 1) as usize];
        }
        // Drop literals already implied by the others
        let all = learnt.clone();
        let mut k = 1;
        while k < learnt.len() {
            let v = (learnt[k] >> 1) as usize;
            let r = self.reason[v];
            let implied = r != NONE
                && self.clauses[r as usize].iter().all(|&l| {
                    let u = (l >> 1) as usize;
                    u == v || self.seen[u] || self.level[u] == 0
                });
            if implied {
                learnt.swap_remove(k);
            } else {
                k += 1;
            }
        }
        all.iter().for_each(|&l| self.seen[(l >> 1) as usize] = false);
        let mut back = 0;
        if learnt.len() > 1 {
            let m = (1..learnt.len()).max_by_key(|&i| self.level[(learnt[i] >> 1) as usize]).unwrap();
            learnt.swap(1, m);
            back = self.level[(learnt[1] >> 1) as usize];
        }
        self.bump /= 0.95;
        (learnt, back)
    }

    /// Restricts decisions to these variables. This is sound when every other
    /// variable is a function of them or irrelevant, as for the logic cone of
    /// a query: once the cone is assigned without conflict, the rest follows.
    pub fn focus(&mut self, vars: &[u32]) {
        for v in std::mem::take(&mut self.heap) {
            self.place[v as usize] = NONE;
        }
        self.scope.fill(false);
        for &v in vars {
            self.scope[v as usize] = true;
            if self.val[v as usize] == UNSET {
                self.insert(v);
            }
        }
    }

    /// Looks for a model with the given literals true. Returns `None` when
    /// the conflict budget runs out.
    pub fn solve(&mut self, assume: &[u32], budget: u64) -> Option<bool> {
        if self.broken {
            return Some(false);
        }
        let stop = self.conflicts + budget;
        let mut round = 1;
        let mut left = 100 * luby(round);
        loop {
            let bad = self.propagate();
            if bad != NONE {
                self.conflicts += 1;
                if self.marks.is_empty() {
                    self.broken = true;
                    return Some(false);
                }
                let (c, back) = self.analyse(bad);
                self.backtrack(back);
                let l = c[0];
                if c.len() == 1 {
                    self.assign(l, NONE);
                } else {
                    let id = self.attach(c);
                    self.assign(l, id);
                }
                left = left.saturating_sub(1);
                continue;
            }
            if self.conflicts >= stop {
                self.backtrack(0);
                return None;
            }
            if left == 0 {
                round += 1;
                left = 100 * luby(round);
                self.backtrack(0);
                continue;
            }
            // Assumptions are the first decisions
            let depth = self.marks.len();
            let next = if depth < assume.len() {
                match self.value(assume[depth]) {
                    1 => {
                        self.marks.push(self.trail.len());
                        continue;
                    }
                    0 => {
                        self.backtrack(0);
                        return Some(false);
                    }
                    _ => assume[depth],
                }
            } else {
                loop {
                    match self.pop() {
                        None => {
                            self.backtrack(0);
                            for &l in &self.trail {
                                self.phase[(l >> 1) as usize] = (l & 1 ^ 1) as u8;
                            }
                            return Some(true);
                        }
                        Some(v) if self.val[v as usize] == UNSET => break v << 1 | (self.phase[v as usize] ^ 1) as u32,
                        _ => {}
                    }
                }
            };
            self.marks.push(self.trail.len());
            self.assign(next, NONE);
        }
    }

    // ---- Binary heap of variables by activity ----
    fn heat(&mut self, v: u32) {
        self.activity[v as usize] += self.bump;
        if self.activity[v as usize] > 1e100 {
            self.activity.iter_mut().for_each(|a| *a *= 1e-100);
            self.bump *= 1e-100;
        }
        if self.place[v as usize] != NONE {
            self.up(self.place[v as usize] as usize);
        }
    }
    fn insert(&mut self, v: u32) {
        self.place[v as usize] = self.heap.len() as u32;
        self.heap.push(v);
        self.up(self.heap.len() - 1);
    }
    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let p = (i - 1) / 2;
            if self.activity[self.heap[i] as usize] <= self.activity[self.heap[p] as usize] {
                break;
            }
            self.swap(i, p);
            i = p;
        }
    }
    fn swap(&mut self, a: usize, b: usize) {
        self.heap.swap(a, b);
        self.place[self.heap[a] as usize] = a as u32;
        self.place[self.heap[b] as usize] = b as u32;
    }
    fn pop(&mut self) -> Option<u32> {
        let v = *self.heap.first()?;
        let last = self.heap.len() - 1;
        self.swap(0, last);
        self.heap.pop();
        self.place[v as usize] = NONE;
        let mut i = 0;
        loop {
            let mut m = i;
            for c in [2 * i + 1, 2 * i + 2] {
                if c < self.heap.len() && self.activity[self.heap[c] as usize] > self.activity[self.heap[m] as usize] {
                    m = c;
                }
            }
            if m == i {
                return Some(v);
            }
            self.swap(i, m);
            i = m;
        }
    }
}

fn luby(mut i: u64) -> u64 {
    loop {
        let k = 64 - i.leading_zeros() as u64;
        if i == (1 << k) - 1 {
            return 1 << (k - 1);
        }
        i -= (1 << (k - 1)) - 1;
    }
}
