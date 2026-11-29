//! Time-to-target analysis.
//!
//! The reachable states of the specification are explored with the same successor relation as model
//! checking (constraints and action constraints included, symmetry and `VIEW` refused). A state that
//! satisfies a `DELTAQ_TARGET` predicate is absorbing: the path stops there. The ΔQ of reaching a
//! target from a state is the bounded unrolling
//!
//! ```text
//! Q₀(target) = det(0)
//! Q₀(other)  = fail
//! Qₖ₊₁(s)    = Σᵢ pᵢ · (δᵢ ; Qₖ(sᵢ))
//! ```
//!
//! for `unroll` steps. `pᵢ` is the probability of the enabled transition and `δᵢ` is that action's ΔQ.
//!
//! Probabilities: among the actions enabled in a state, one is chosen with probability proportional to
//! its weight (default 1). A successor of that action is then chosen uniformly, so two values of an
//! `\in` are equally likely. This resolves TLA+ nondeterminism as randomness; the specification does
//! not say so. Enabled actions are alternatives, not a race. A race of parallel activities is written
//! with `first(...)` on the single action that runs them.
//!
//! Delays on distinct steps are independent, and a step is drawn afresh every time it is taken.
//! Anything that has not reached a target within `unroll` steps — a retry loop that has not exited, a
//! lost transition, a state with no way out — is failure. The part of that failure that was still in a
//! state from which a target remains reachable is reported as `truncated`; raise `unroll` to move it
//! into the distribution. Success past the time horizon is `tail`, which is not failure and which no
//! deadline on the grid can claim.
//!
//! Sampling walks the same probabilistic graph and draws each step's delay from its ΔQ, so a Monte
//! Carlo histogram estimates this discrete result (not the continuous distributions the constructors
//! were discretised from).

use super::parse::{ActionAnn, DeltaqSpec};
use super::{DeltaQ, Draw, Grid, Rng, ORDER_EPS};
use crate::cfg::parse_config;
use crate::checker::{CheckOptions, Checker, FpSet};
use crate::cli::{basename, dirname, file_resolver, path_join, path_resolve, setup_error_json};
use crate::host::HostRef;
use crate::intern::Fail;
use crate::model::{build_model, state_pred, Action, Model, Pred};
use crate::modules::SourceResolver;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug)]
pub struct AnalysisError {
    pub message: String,
    pub code: i32,
}

#[derive(Clone, Debug)]
pub struct Deadline {
    pub t: f64,
    /// `P(reach a target by t)`.
    pub within: f64,
    /// `P(not reached by t) = 1 − within`.
    pub timeout: f64,
}

#[derive(Clone, Debug)]
pub struct Quantile {
    pub p: f64,
    pub t: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Milestone {
    pub p: f64,
    pub by: f64,
    pub actual: f64,
    pub met: bool,
}

#[derive(Clone, Debug)]
pub struct Requirement {
    pub met: bool,
    pub milestones: Vec<Milestone>,
    pub fail_at_most: Option<f64>,
    pub failure: f64,
    pub failure_met: bool,
}

#[derive(Clone, Debug)]
pub struct ActionInfo {
    pub name: String,
    pub annotated: bool,
    pub weight: f64,
    pub source: String,
    pub failure: f64,
}

#[derive(Clone, Debug)]
pub struct Simulation {
    pub traces: u64,
    pub seed: u64,
    pub success: f64,
    pub failure: f64,
    pub tail: f64,
    pub deadlines: Vec<Deadline>,
    /// Largest absolute gap between the empirical CDF and the analytic CDF, over the grid.
    pub max_abs_cdf_error: f64,
}

pub struct Report {
    pub met: bool,
    pub targets: Vec<String>,
    pub dt: f64,
    pub horizon: f64,
    pub bins: usize,
    pub unroll: u32,
    pub states: usize,
    pub initial: usize,
    pub outcome: DeltaQ,
    pub truncated: f64,
    pub deadlines: Vec<Deadline>,
    pub quantiles: Vec<Quantile>,
    pub actions: Vec<ActionInfo>,
    pub requirement: Option<Requirement>,
    pub simulation: Option<Simulation>,
    pub warnings: Vec<String>,
}

struct Edge {
    action: usize,
    to: u32,
}

struct Choice {
    action: usize,
    to: u32,
    prob: f64,
}

fn choices(edges: &[Edge], weights: &[f64]) -> Vec<Choice> {
    let mut groups: Vec<(usize, Vec<u32>)> = vec![];
    for e in edges {
        if let Some(g) = groups.iter_mut().find(|g| g.0 == e.action) {
            g.1.push(e.to);
        } else {
            groups.push((e.action, vec![e.to]));
        }
    }
    let wsum: f64 = groups.iter().map(|g| weights[g.0]).sum();
    if wsum <= 0.0 {
        return vec![];
    }
    let mut out = Vec::new();
    for (action, tos) in groups {
        let each = (weights[action] / wsum) / tos.len() as f64;
        for to in tos {
            out.push(Choice {
                action,
                to,
                prob: each,
            });
        }
    }
    out
}

fn err_msg(message: impl Into<String>, code: i32) -> AnalysisError {
    AnalysisError {
        message: message.into(),
        code,
    }
}

fn eval_err(ck: &Checker, e: &Fail) -> AnalysisError {
    err_msg(ck.describe_err(e, true), 150)
}

/// The ΔQ of reaching a target from the initial states, plus the queries named in the configuration.
/// `traces == 0` skips the Monte Carlo estimate.
pub fn analyze(model: &Model, traces: u64, seed: u64) -> Result<Report, AnalysisError> {
    let spec = &model.deltaq;
    if !spec.present {
        return Err(err_msg(
            "the configuration has no ΔQ annotations. Add DELTAQ lines, a DELTAQ_TARGET predicate and, if you want numbers, a DELTAQ_DEADLINE. See the README.",
            151,
        ));
    }
    if spec.targets.is_empty() {
        return Err(err_msg(
            "DELTAQ_TARGET names the state predicate whose reaching time is measured.",
            151,
        ));
    }
    if model.symmetry.is_some() || model.view.is_some() {
        return Err(err_msg("ΔQ analysis does not support SYMMETRY or VIEW: both change which states are distinguished, and the distribution is over the concrete states.", 151));
    }
    if model.actions.is_empty() {
        return Err(err_msg("the specification has no next-state actions.", 151));
    }
    let targets = spec
        .targets
        .iter()
        .map(|n| state_pred(model, n))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| match *e {
            Fail::Tla(t) => err_msg(t.msg, 151),
            Fail::Check { message, .. } => err_msg(message, 150),
            Fail::Found => err_msg("internal error", 150),
        })?;
    for ann in &spec.actions {
        if !model.actions.iter().any(|a| ann_matches(ann, a)) {
            let known: Vec<String> = model.actions.iter().map(action_key).collect();
            return Err(err_msg(format!("DELTAQ annotates {}, which is not an action of the next-state relation. Actions: {}.", ann.name, known.join(", ")), 151));
        }
    }

    let grid = spec.grid;
    let mut dqs = Vec::with_capacity(model.actions.len());
    let mut weights = Vec::with_capacity(model.actions.len());
    let mut actions = Vec::with_capacity(model.actions.len());
    let mut warnings = Vec::new();
    for a in &model.actions {
        let key = action_key(a);
        if let Some(ann) = spec.actions.iter().find(|ann| ann_matches(ann, a)) {
            // A parameter-specific annotation wins over the bare operator name.
            let specific = spec.actions.iter().find(|ann| ann.name == key);
            let ann = specific.unwrap_or(ann);
            dqs.push(ann.dq.clone());
            weights.push(ann.weight);
            actions.push(ActionInfo {
                name: key,
                annotated: true,
                weight: ann.weight,
                source: ann.source.clone(),
                failure: ann.dq.fail(),
            });
        } else {
            dqs.push(DeltaQ::instant(&grid));
            weights.push(1.0);
            actions.push(ActionInfo {
                name: key.clone(),
                annotated: false,
                weight: 1.0,
                source: "det(0)".into(),
                failure: 0.0,
            });
            warnings.push(format!("{key} has no ΔQ annotation; it is taken to complete immediately (det(0), weight 1)"));
        }
    }
    for &t in spec
        .deadlines
        .iter()
        .chain(spec.milestones.iter().map(|m| &m.1))
    {
        if t > grid.last() + 1e-9 {
            warnings.push(format!(
                "time {t} is past the horizon {}; P(reach by then) ignores the tail, so it is only a lower bound. Raise horizon.",
                grid.last()
            ));
        }
    }

    let (states_n, initial, edges, target, init_ids) = explore(model, &targets, spec.limit)?;
    let (outcome, truncated, drift) = solve(
        &edges,
        &target,
        &init_ids,
        &dqs,
        &weights,
        spec.unroll,
        &grid,
    );
    if drift > 1e-4 {
        warnings.push(format!(
            "the probability check drifted by {drift:.2e}; the distribution is approximate"
        ));
    }
    if truncated >= 1e-3 {
        warnings.push(format!(
            "{:.4} of the probability was still able to reach a target after {} steps and was counted as failure. Raise unroll to follow those paths further.",
            truncated, spec.unroll
        ));
    }
    warnings.sort();
    warnings.dedup();

    let deadlines = spec
        .deadlines
        .iter()
        .map(|&t| deadline(&outcome, t))
        .collect::<Vec<_>>();
    let quantiles = [0.5, 0.9, 0.95, 0.99]
        .iter()
        .map(|&p| Quantile {
            t: outcome.quantile(p),
            p,
        })
        .collect();
    let requirement = build_requirement(spec, &outcome)?;
    let met = requirement.as_ref().map(|r| r.met).unwrap_or(true);
    let simulation = if traces == 0 {
        None
    } else {
        Some(simulate(
            &edges,
            &target,
            &init_ids,
            &dqs,
            &weights,
            spec.unroll,
            &outcome,
            &spec.deadlines,
            traces,
            seed,
        ))
    };
    Ok(Report {
        met,
        targets: spec.targets.clone(),
        dt: spec.dt,
        horizon: grid.last(),
        bins: grid.bins,
        unroll: spec.unroll,
        states: states_n,
        initial,
        outcome,
        truncated,
        deadlines,
        quantiles,
        actions,
        requirement,
        simulation,
        warnings,
    })
}

fn ann_matches(ann: &ActionAnn, action: &Action) -> bool {
    let full = action_key(action);
    ann.name == full || (ann.name == action.name && !ann.name.contains('('))
}

fn action_key(a: &Action) -> String {
    format!("{}{}", a.name, a.params)
}

fn deadline(q: &DeltaQ, t: f64) -> Deadline {
    let within = q.cdf(t);
    Deadline {
        t,
        within,
        timeout: 1.0 - within,
    }
}

fn build_requirement(
    spec: &DeltaqSpec,
    outcome: &DeltaQ,
) -> Result<Option<Requirement>, AnalysisError> {
    if spec.milestones.is_empty() && spec.fail_at_most.is_none() {
        return Ok(None);
    }
    let bound = DeltaQ::requirement(&spec.grid, &spec.milestones, spec.fail_at_most)
        .map_err(|m| err_msg(m, 151))?;
    let milestones = spec
        .milestones
        .iter()
        .map(|&(p, by)| {
            let actual = outcome.cdf(by);
            Milestone {
                p,
                by,
                actual,
                met: actual + ORDER_EPS >= p,
            }
        })
        .collect();
    let failure = outcome.fail();
    let failure_met = match spec.fail_at_most {
        Some(f) => failure <= f + ORDER_EPS,
        None => true,
    };
    let met = outcome.better_than(&bound, ORDER_EPS);
    Ok(Some(Requirement {
        met,
        milestones,
        fail_at_most: spec.fail_at_most,
        failure,
        failure_met,
    }))
}

fn explore(
    model: &Model,
    targets: &[Pred],
    limit: usize,
) -> Result<(usize, usize, Vec<Vec<Edge>>, Vec<bool>, Vec<u32>), AnalysisError> {
    let ck = Checker::new(
        model,
        CheckOptions {
            check_deadlock: false,
            record_graph: false,
            par: None,
        },
    );
    if let Some(r) = ck.check_assumptions() {
        return Err(err_msg(
            r.message
                .unwrap_or_else(|| format!("the specification's assumption is {}", r.status)),
            if r.status == "assumption" { 10 } else { 150 },
        ));
    }
    let found = ck.init_states().map_err(|r| {
        err_msg(
            r.message
                .unwrap_or_else(|| "the initial states could not be computed".into()),
            150,
        )
    })?;
    if found.is_empty() {
        return Err(err_msg("the specification has no initial state.", 151));
    }
    let mut fps = FpSet::new();
    let mut states = Vec::new();
    let mut edges: Vec<Vec<Edge>> = Vec::new();
    let mut target = Vec::new();
    let mut init_ids = Vec::new();
    let consider = |ck: &Checker,
                    s: &crate::eval::StateRef,
                    fps: &mut FpSet,
                    states: &mut Vec<crate::eval::StateRef>,
                    edges: &mut Vec<Vec<Edge>>,
                    target: &mut Vec<bool>|
     -> Result<Option<u32>, AnalysisError> {
        for c in &model.constraints {
            match ck.eval_pred(c, s, None) {
                Ok(false) => return Ok(None),
                Ok(true) => {}
                Err(e) => return Err(eval_err(ck, &e)),
            }
        }
        let fp = ck.fingerprint(s).map_err(|e| eval_err(ck, &e))?;
        let id = states.len() as u32;
        if let Some(existing) = fps.put(fp, id) {
            return Ok(Some(existing));
        }
        let is_t = is_target(ck, targets, s)?;
        states.push(s.clone());
        edges.push(vec![]);
        target.push(is_t);
        Ok(Some(id))
    };
    for s in &found {
        if let Some(id) = consider(&ck, s, &mut fps, &mut states, &mut edges, &mut target)? {
            if !init_ids.contains(&id) {
                init_ids.push(id);
            }
        }
    }
    if init_ids.is_empty() {
        return Err(err_msg(
            "every initial state is excluded by a CONSTRAINT.",
            151,
        ));
    }
    let mut head = 0;
    while head < states.len() {
        if states.len() > limit {
            return Err(err_msg(format!("ΔQ analysis stopped after {limit} distinct states. Raise limit in DELTAQ_OPTIONS, or add a CONSTRAINT. The distribution is over the whole reachable graph, so a model that is too large to enumerate has no exact ΔQ here; sample it with -traces only after it fits."), 151));
        }
        let s_id = head;
        head += 1;
        if target[s_id] {
            continue;
        }
        let here = states[s_id].clone();
        let mut succs = Vec::new();
        let mut acts = Vec::new();
        ck.successors(&here, &mut succs, &mut acts)
            .map_err(|e| eval_err(&ck, &e))?;
        for (succ, ai) in succs.into_iter().zip(acts) {
            let mut keep = true;
            for c in &model.constraints {
                match ck.eval_pred(c, &succ, None) {
                    Ok(false) => keep = false,
                    Ok(true) => {}
                    Err(e) => return Err(eval_err(&ck, &e)),
                }
                if !keep {
                    break;
                }
            }
            if keep {
                for c in &model.action_constraints {
                    match ck.eval_pred(c, &here, Some(&succ)) {
                        Ok(false) => keep = false,
                        Ok(true) => {}
                        Err(e) => return Err(eval_err(&ck, &e)),
                    }
                    if !keep {
                        break;
                    }
                }
            }
            if !keep {
                continue;
            }
            if let Some(to) = consider(&ck, &succ, &mut fps, &mut states, &mut edges, &mut target)?
            {
                edges[s_id].push(Edge {
                    action: ai as usize,
                    to,
                });
            }
        }
    }
    Ok((states.len(), init_ids.len(), edges, target, init_ids))
}

fn is_target(
    ck: &Checker,
    targets: &[Pred],
    s: &crate::eval::StateRef,
) -> Result<bool, AnalysisError> {
    for p in targets {
        match ck.eval_pred(p, s, None) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => return Err(eval_err(ck, &e)),
        }
    }
    Ok(false)
}

/// Returns the outcome, the truncated mass, and the gap between the ΔQ's atoms and a parallel
/// probability-only iteration (a check that the two agree).
fn solve(
    edges: &[Vec<Edge>],
    target: &[bool],
    init: &[u32],
    dqs: &[DeltaQ],
    weights: &[f64],
    unroll: u32,
    grid: &Grid,
) -> (DeltaQ, f64, f64) {
    let n = target.len();
    let mut cur = vec![DeltaQ::never(grid); n];
    for (i, is_t) in target.iter().enumerate() {
        if *is_t {
            cur[i] = DeltaQ::instant(grid);
        }
    }
    for _ in 0..unroll {
        let mut nxt = cur.clone();
        for s in 0..n {
            if target[s] {
                continue;
            }
            nxt[s] = step_dq(&choices(&edges[s], weights), dqs, &cur, target, grid);
        }
        cur = nxt;
    }
    let outcome = mix_states(&cur, init);

    let mut residual = vec![0.0; n];
    let share = 1.0 / init.len() as f64;
    let mut absorbed = 0.0;
    let mut failed = 0.0;
    for &i in init {
        if target[i as usize] {
            absorbed += share;
        } else {
            residual[i as usize] += share;
        }
    }
    for _ in 0..unroll {
        let mut nxt = vec![0.0; n];
        for s in 0..n {
            let p = residual[s];
            if p == 0.0 {
                continue;
            }
            let ch = choices(&edges[s], weights);
            if ch.is_empty() {
                failed += p;
                continue;
            }
            for c in &ch {
                let pf = dqs[c.action].fail();
                failed += p * c.prob * pf;
                let ps = p * c.prob * (1.0 - pf);
                if target[c.to as usize] {
                    absorbed += ps;
                } else {
                    nxt[c.to as usize] += ps;
                }
            }
        }
        residual = nxt;
    }
    let truncated: f64 = residual.iter().sum();
    let drift = (outcome.success() - absorbed)
        .abs()
        .max((outcome.fail() - (failed + truncated)).abs());
    (outcome, truncated, drift)
}

fn step_dq(ch: &[Choice], dqs: &[DeltaQ], cont: &[DeltaQ], target: &[bool], grid: &Grid) -> DeltaQ {
    if ch.is_empty() {
        return DeltaQ::never(grid);
    }
    let parts: Vec<(f64, DeltaQ)> = ch
        .iter()
        .map(|c| {
            let next = if target[c.to as usize] {
                DeltaQ::instant(grid)
            } else {
                cont[c.to as usize].clone()
            };
            (
                c.prob,
                dqs[c.action]
                    .seq(&next)
                    .expect("annotations share the configuration's grid"),
            )
        })
        .collect();
    DeltaQ::mix(&parts).expect("the step is a mixture of its own transitions")
}

fn mix_states(cur: &[DeltaQ], init: &[u32]) -> DeltaQ {
    let parts: Vec<(f64, DeltaQ)> = init
        .iter()
        .map(|&i| (1.0, cur[i as usize].clone()))
        .collect();
    DeltaQ::mix(&parts).expect("there is an initial state")
}

fn simulate(
    edges: &[Vec<Edge>],
    target: &[bool],
    init: &[u32],
    dqs: &[DeltaQ],
    weights: &[f64],
    unroll: u32,
    analytic: &DeltaQ,
    deadlines: &[f64],
    traces: u64,
    seed: u64,
) -> Simulation {
    let bins = analytic.pmf().len();
    let mut hist = vec![0u64; bins];
    let mut late = 0u64;
    let mut never = 0u64;
    let mut rng = Rng::new(seed);
    let prepared: Vec<Vec<Choice>> = edges.iter().map(|e| choices(e, weights)).collect();
    for _ in 0..traces {
        match one_trace(&prepared, target, init, dqs, unroll, bins, &mut rng) {
            End::Bin(i) => hist[i] += 1,
            End::Late => late += 1,
            End::Never => never += 1,
        }
    }
    let n = traces as f64;
    let mut acc = 0.0;
    let mut max_abs = 0.0f64;
    for (i, h) in hist.iter().enumerate() {
        acc += *h as f64 / n;
        max_abs = max_abs.max((acc - analytic.cdf_index(i)).abs());
    }
    Simulation {
        traces,
        seed,
        success: (traces - never) as f64 / n,
        failure: never as f64 / n,
        tail: late as f64 / n,
        deadlines: deadlines
            .iter()
            .map(|&t| {
                let k = analytic.grid().index_at_most(t);
                let within = match k {
                    Some(k) => hist[..=k].iter().sum::<u64>() as f64 / n,
                    None => 0.0,
                };
                Deadline {
                    t,
                    within,
                    timeout: 1.0 - within,
                }
            })
            .collect(),
        max_abs_cdf_error: max_abs,
    }
}

enum End {
    Bin(usize),
    Late,
    Never,
}

fn one_trace(
    choices: &[Vec<Choice>],
    target: &[bool],
    init: &[u32],
    dqs: &[DeltaQ],
    unroll: u32,
    bins: usize,
    rng: &mut Rng,
) -> End {
    let mut s = init[rng.below(init.len())] as usize;
    let mut acc = 0usize;
    let mut late = false;
    if target[s] {
        return End::Bin(0);
    }
    for _ in 0..unroll {
        let ch = &choices[s];
        if ch.is_empty() {
            return End::Never;
        }
        let c = pick(ch, rng.unit());
        match dqs[c.action].draw(rng.unit()) {
            Draw::Never => return End::Never,
            Draw::Late => late = true,
            Draw::Bin(i) => {
                if !late {
                    acc += i;
                    if acc >= bins {
                        late = true;
                    }
                }
            }
        }
        s = c.to as usize;
        if target[s] {
            return if late { End::Late } else { End::Bin(acc) };
        }
    }
    End::Never
}

fn pick(ch: &[Choice], u: f64) -> &Choice {
    let mut acc = 0.0;
    for c in ch {
        acc += c.prob;
        if u < acc {
            return c;
        }
    }
    ch.last().expect("an enabled state has a transition")
}

impl Report {
    pub fn exit_code(&self) -> i32 {
        if self.met {
            0
        } else {
            12
        }
    }

    pub fn text(&self) -> String {
        let mut o = String::new();
        let names = self.targets.join(", ");
        o.push_str(&format!("ΔQ of reaching {names}\n"));
        o.push_str(&format!(
            "states: {} ({} initial)    grid: dt={}, 0..{} ({} points)    unroll: {} steps\n\n",
            self.states,
            self.initial,
            num(self.dt),
            num(self.horizon),
            self.bins,
            self.unroll
        ));
        let q = &self.outcome;
        report_row(&mut o, &format!("P(reach {names})"), &prob(q.success()));
        report_row(&mut o, "P(never)", &prob(q.fail()));
        report_row(&mut o, "  of which truncated", &prob(self.truncated));
        report_row(&mut o, "  tail past the horizon", &prob(q.tail()));
        if !self.deadlines.is_empty() {
            o.push('\n');
            for d in &self.deadlines {
                report_row(
                    &mut o,
                    &format!("P(reach by {})", num(d.t)),
                    &prob(d.within),
                );
                report_row(
                    &mut o,
                    &format!("P(not reached by {})", num(d.t)),
                    &prob(d.timeout),
                );
            }
        }
        o.push_str("\nQuantiles of the improper CDF (the smallest t with CDF(t) ≥ p):\n");
        for qu in &self.quantiles {
            match qu.t {
                Some(t) => o.push_str(&format!("  {:5.0}%   {}\n", qu.p * 100.0, num(t))),
                None => o.push_str(&format!(
                    "  {:5.0}%   not reached (success mass is {})\n",
                    qu.p * 100.0,
                    prob(q.success())
                )),
            }
        }
        o.push_str("\nCDF\n  t          CDF\n");
        for t in cdf_rows(self) {
            o.push_str(&format!("  {:<8}   {}\n", num(t), prob(q.cdf(t))));
        }
        if let Some(req) = &self.requirement {
            o.push_str(&format!("\nRequirement: {}\n", req_text(req)));
            for m in &req.milestones {
                o.push_str(&format!(
                    "  by {}: CDF {}, required {}  {}\n",
                    num(m.by),
                    prob(m.actual),
                    prob(m.p),
                    if m.met { "met" } else { "not met" }
                ));
            }
            if let Some(f) = req.fail_at_most {
                o.push_str(&format!(
                    "  failure {}, allowed {}  {}\n",
                    prob(req.failure),
                    prob(f),
                    if req.failure_met { "met" } else { "not met" }
                ));
            }
        }
        o.push_str("\nActions\n");
        for a in &self.actions {
            let mark = if a.annotated { "" } else { "  (default)" };
            o.push_str(&format!(
                "  {}  weight {}  failure {}  {}{mark}\n",
                a.name,
                num(a.weight),
                prob(a.failure),
                a.source
            ));
        }
        if let Some(sim) = &self.simulation {
            o.push_str(&format!(
                "\nMonte Carlo, {} traces, seed {}\n  P(reach) {}    P(never) {}    tail {}\n  largest |empirical CDF − analytic CDF| on the grid: {}\n",
                sim.traces,
                sim.seed,
                prob(sim.success),
                prob(sim.failure),
                prob(sim.tail),
                prob(sim.max_abs_cdf_error)
            ));
            for d in &sim.deadlines {
                o.push_str(&format!(
                    "  P(reach by {}) {}    P(not reached by then) {}\n",
                    num(d.t),
                    prob(d.within),
                    prob(d.timeout)
                ));
            }
            o.push_str("  The samples are drawn from the discrete ΔQ, so they estimate the analytic result.\n");
        }
        if !self.warnings.is_empty() {
            o.push('\n');
            for w in &self.warnings {
                o.push_str(&format!("Warning: {w}\n"));
            }
        }
        o.push_str("\nAssumptions: enabled actions are a probabilistic choice with the given weights (default 1),\n");
        o.push_str("and the successors of the chosen action are uniform. Delays are independent and are drawn\n");
        o.push_str("again each time the action is taken. Enabled actions are alternatives, not a race; write\n");
        o.push_str("first(...) on one action for activities that run together. Paths that have not reached the\n");
        o.push_str("target within `unroll` steps count as failure. The CDF is the discrete one.\n");
        o
    }

    pub fn json(&self) -> String {
        let mut o = String::from("{");
        field(
            &mut o,
            "status",
            &json_str(if self.met { "ok" } else { "requirement" }),
            true,
        );
        field(
            &mut o,
            "met",
            if self.met { "true" } else { "false" },
            false,
        );
        field(&mut o, "code", &self.exit_code().to_string(), false);
        field(&mut o, "targets", &json_strings(&self.targets), false);
        field(&mut o, "dt", &num(self.dt), false);
        field(&mut o, "horizon", &num(self.horizon), false);
        field(&mut o, "bins", &self.bins.to_string(), false);
        field(&mut o, "unroll", &self.unroll.to_string(), false);
        field(&mut o, "states", &self.states.to_string(), false);
        field(&mut o, "initial", &self.initial.to_string(), false);
        field(&mut o, "success", &num(self.outcome.success()), false);
        field(&mut o, "failure", &num(self.outcome.fail()), false);
        field(&mut o, "truncated", &num(self.truncated), false);
        field(&mut o, "tail", &num(self.outcome.tail()), false);
        field(&mut o, "onGrid", &num(self.outcome.on_grid()), false);
        field(&mut o, "deadlines", &json_deadlines(&self.deadlines), false);
        field(&mut o, "quantiles", &json_quantiles(&self.quantiles), false);
        field(&mut o, "pmf", &json_nums(self.outcome.pmf()), false);
        field(&mut o, "actions", &json_actions(&self.actions), false);
        match &self.requirement {
            Some(r) => field(&mut o, "requirement", &json_requirement(r), false),
            None => field(&mut o, "requirement", "null", false),
        }
        match &self.simulation {
            Some(s) => field(&mut o, "simulation", &json_sim(s), false),
            None => field(&mut o, "simulation", "null", false),
        }
        field(&mut o, "warnings", &json_strings(&self.warnings), false);
        field(&mut o, "report", &json_str(&self.text()), false);
        o.push('}');
        o
    }
}

fn cdf_rows(r: &Report) -> Vec<f64> {
    let mut ts = vec![0.0, r.horizon];
    let steps = 8;
    for i in 1..steps {
        ts.push(r.horizon * i as f64 / steps as f64);
    }
    for d in &r.deadlines {
        ts.push(d.t);
    }
    for q in &r.quantiles {
        if let Some(t) = q.t {
            ts.push(t);
        }
    }
    ts.retain(|t| *t >= 0.0 && *t <= r.horizon + 1e-9);
    ts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ts.dedup_by(|a, b| (*a - *b).abs() <= r.dt * 0.25 + 1e-9);
    ts
}

fn req_text(r: &Requirement) -> String {
    let mut parts = Vec::new();
    for m in &r.milestones {
        parts.push(format!("{} by {}", prob(m.p), num(m.by)));
    }
    if let Some(f) = r.fail_at_most {
        parts.push(format!("failure at most {}", prob(f)));
    }
    format!(
        "{} — {}",
        parts.join(", "),
        if r.met { "met" } else { "not met" }
    )
}

fn report_row(o: &mut String, label: &str, value: &str) {
    o.push_str(&format!("{label:<26}{value}\n"));
}

fn num(x: f64) -> String {
    if !x.is_finite() {
        return "0".into();
    }
    let s = format!("{x:.8}");
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}
fn prob(x: f64) -> String {
    format!("{x:.4}")
}

fn field(o: &mut String, name: &str, value: &str, first: bool) {
    if !first {
        o.push(',');
    }
    o.push('"');
    o.push_str(name);
    o.push_str("\":");
    o.push_str(value);
}
fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
fn json_strings(xs: &[String]) -> String {
    let mut o = String::from("[");
    for (i, s) in xs.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&json_str(s));
    }
    o.push(']');
    o
}
fn json_nums(xs: &[f64]) -> String {
    let mut o = String::from("[");
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&num(*x));
    }
    o.push(']');
    o
}
fn json_deadlines(xs: &[Deadline]) -> String {
    let mut o = String::from("[");
    for (i, d) in xs.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&format!(
            "{{\"t\":{},\"within\":{},\"timeout\":{}}}",
            num(d.t),
            num(d.within),
            num(d.timeout)
        ));
    }
    o.push(']');
    o
}
fn json_quantiles(xs: &[Quantile]) -> String {
    let mut o = String::from("[");
    for (i, q) in xs.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        let t = match q.t {
            Some(t) => num(t),
            None => "null".into(),
        };
        o.push_str(&format!("{{\"p\":{},\"t\":{t}}}", num(q.p)));
    }
    o.push(']');
    o
}
fn json_actions(xs: &[ActionInfo]) -> String {
    let mut o = String::from("[");
    for (i, a) in xs.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&format!(
            "{{\"name\":{},\"annotated\":{},\"weight\":{},\"failure\":{},\"source\":{}}}",
            json_str(&a.name),
            if a.annotated { "true" } else { "false" },
            num(a.weight),
            num(a.failure),
            json_str(&a.source)
        ));
    }
    o.push(']');
    o
}
fn json_requirement(r: &Requirement) -> String {
    let mut milestones = String::from("[");
    for (i, m) in r.milestones.iter().enumerate() {
        if i > 0 {
            milestones.push(',');
        }
        milestones.push_str(&format!(
            "{{\"p\":{},\"by\":{},\"actual\":{},\"met\":{}}}",
            num(m.p),
            num(m.by),
            num(m.actual),
            if m.met { "true" } else { "false" }
        ));
    }
    milestones.push(']');
    let fail = match r.fail_at_most {
        Some(f) => num(f),
        None => "null".into(),
    };
    format!(
        "{{\"met\":{},\"milestones\":{milestones},\"failAtMost\":{fail},\"failure\":{},\"failureMet\":{}}}",
        if r.met { "true" } else { "false" },
        num(r.failure),
        if r.failure_met { "true" } else { "false" }
    )
}
fn json_sim(s: &Simulation) -> String {
    format!(
        "{{\"traces\":{},\"seed\":{},\"success\":{},\"failure\":{},\"tail\":{},\"deadlines\":{},\"maxAbsCdfError\":{}}}",
        s.traces,
        s.seed,
        num(s.success),
        num(s.failure),
        num(s.tail),
        json_deadlines(&s.deadlines),
        num(s.max_abs_cdf_error)
    )
}

const USAGE: &str = "\
everystate deltaq — the ΔQ of the time to reach a target state

Usage: everystate deltaq [options] SPEC[.tla]

  -config FILE   configuration (default: SPEC.cfg)
  -json          print one JSON object instead of the text report
  -traces N      also sample N behaviours and compare them with the analytic ΔQ
  -seed N        seed of -traces (default 1; the same seed repeats the sample)

Annotations live in the configuration, next to INVARIANT. Model checking ignores them.

  DELTAQ_OPTIONS dt = 1, horizon = 256, unroll = 32, limit = 100000
  DELTAQ Send = seq(det(1), first(lose(0.2, exp(0.05)), det(40))) weight 1
  DELTAQ_TARGET Done
  DELTAQ_DEADLINE 100
  DELTAQ_REQUIRE 0.95 BY 200, FAIL <= 0.01

Exit status: 0 the requirement is met (or none was asked), 12 it is not,
10 assumption, 150 the specification cannot be read, 151 the configuration cannot be used.
";

pub fn run_cli(argv: &[String], host: HostRef, library_paths: &[String]) -> i32 {
    let mut spec: Option<String> = None;
    let mut config: Option<String> = None;
    let mut json = false;
    let mut traces = 0u64;
    let mut seed: u64 = 1;
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        match a {
            "-config" => {
                i += 1;
                config = argv.get(i).cloned();
                if config.is_none() {
                    host.print("Error: -config expects a file\n");
                    return 1;
                }
            }
            "-json" => json = true,
            "-traces" | "-num" => {
                i += 1;
                match argv.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    Some(n) => traces = n.min(5_000_000),
                    None => {
                        host.print("Error: -traces expects a positive integer\n");
                        return 1;
                    }
                }
            }
            "-seed" => {
                i += 1;
                match argv.get(i).and_then(|s| s.parse::<i64>().ok()) {
                    Some(n) => seed = n as u64,
                    None => {
                        host.print("Error: -seed expects an integer\n");
                        return 1;
                    }
                }
            }
            "-h" | "-help" | "--help" => {
                host.print(USAGE);
                return 0;
            }
            _ if a.starts_with('-') => {
                host.print(&format!("Error: unknown option {a}\n{USAGE}"));
                return 1;
            }
            _ => {
                if spec.is_some() {
                    host.print(&format!("Error: unexpected argument {a}\n"));
                    return 1;
                }
                spec = Some(a.to_string());
            }
        }
        i += 1;
    }
    let spec = match spec {
        Some(s) => s,
        None => {
            host.print(&format!("Error: Missing input TLA+ module.\n{USAGE}"));
            return 1;
        }
    };
    let spec_path = if spec.ends_with(".tla") {
        spec
    } else {
        format!("{spec}.tla")
    };
    let dir = dirname(&path_resolve(&host.cwd(), &spec_path));
    let root_name = basename(&spec_path, ".tla").to_string();
    let mut cfg_path = config.clone().unwrap_or_else(|| format!("{root_name}.cfg"));
    if !cfg_path.ends_with(".cfg")
        && !host.exists(&cfg_path)
        && !host.exists(&path_join(&dir, &cfg_path))
    {
        cfg_path.push_str(".cfg");
    }
    if !host.exists(&cfg_path) || config.is_none() {
        let in_dir = path_join(&dir, &cfg_path);
        if host.exists(&in_dir) {
            cfg_path = in_dir;
        }
    }
    let mut libs = vec![dir];
    libs.extend(library_paths.iter().cloned());
    let resolve: SourceResolver = file_resolver(host.clone(), libs, Rc::new(RefCell::new(vec![])));
    let setup = (|| {
        if !host.exists(&cfg_path) {
            return crate::intern::err("config", format!("TLC encountered the following error reading the configuration file {cfg_path}:\nFile not found."));
        }
        let text =
            String::from_utf8_lossy(&host.read_file(&cfg_path).unwrap_or_default()).into_owned();
        let cfg = parse_config(&text)?;
        build_model(&root_name, resolve, &cfg, host.clone())
    })();
    let model = match setup {
        Ok(m) => m,
        Err(e) => {
            let (body, code) = setup_error_json(&e);
            if json {
                host.print(&format!("{body}\n"));
            } else {
                let msg = match &*e {
                    Fail::Tla(t) => t.msg.clone(),
                    Fail::Check { message, .. } => message.clone(),
                    Fail::Found => "internal error during setup".into(),
                };
                host.print(&format!("{msg}\n"));
            }
            return code;
        }
    };
    match analyze(&model, traces, seed) {
        Ok(report) => {
            if json {
                host.print(&format!("{}\n", report.json()));
            } else {
                host.print(&report.text());
            }
            report.exit_code()
        }
        Err(e) => {
            if json {
                host.print(&format!(
                    "{{\"status\":\"error\",\"code\":{},\"message\":{}}}\n",
                    e.code,
                    json_str(&e.message)
                ));
            } else {
                host.print(&format!("Error: {}\n", e.message));
            }
            e.code
        }
    }
}

/// Remove the bogus fpset import usage by keeping FpSet::new only.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::checker::{CheckOptions, NoEvents};
    use crate::host::NullHost;
    use crate::liveness::model_check;
    use crate::modules::SourceResolver;

    fn load(name: &str, src: &str, cfg: &str) -> Model {
        let cfg = parse_config(cfg).unwrap_or_else(|e| panic!("{e:?}"));
        let src = src.to_string();
        let module = name.to_string();
        let resolve: SourceResolver =
            Box::new(move |n: &str| if n == module { Some(src.clone()) } else { None });
        build_model(name, resolve, &cfg, Rc::new(NullHost)).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }

    #[test]
    fn annotations_do_not_change_model_checking() {
        let src = include_str!("../../examples/Counter.tla");
        let plain = include_str!("../../examples/Counter.cfg");
        let with = format!("{plain}\nDELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4\nDELTAQ Next = det(1)\nDELTAQ_TARGET NeverFour\n");
        let opts = CheckOptions {
            check_deadlock: false,
            record_graph: false,
            par: None,
        };
        let m1 = load("Counter", src, plain);
        let m2 = load("Counter", src, &with);
        let (a, _) = model_check(&m1, opts, &mut NoEvents);
        let opts = CheckOptions {
            check_deadlock: false,
            record_graph: false,
            par: None,
        };
        let (b, _) = model_check(&m2, opts, &mut NoEvents);
        assert_eq!(a.status, b.status);
        assert_eq!(a.status, "invariant");
        assert_eq!(a.name.as_deref(), Some("NeverFour"));
        assert_eq!(a.generated, b.generated);
        assert_eq!(a.distinct, b.distinct);
        assert_eq!(a.generated, 5);
        assert_eq!(a.distinct, 5);
    }

    const GEO: &str = "\
---- MODULE G ----
VARIABLE s
Init == s = 0
Ok == s = 0 /\\ s' = 1
Loop == s = 0 /\\ s' = 0
Next == Ok \\/ Loop
Spec == Init /\\ [][Next]_s
Done == s = 1
====
";

    #[test]
    fn geometric_retries_match_the_closed_form() {
        let cfg = "\
SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4
DELTAQ Ok = det(2) weight 1
DELTAQ Loop = det(2) weight 1
DELTAQ_TARGET Done
DELTAQ_DEADLINE 4
DELTAQ_REQUIRE 0.7 BY 4
";
        let model = load("G", GEO, cfg);
        let report = analyze(&model, 0, 1).unwrap();
        let q = &report.outcome;
        // P(done at step k) = 2^{-k} at time 2k, for k = 1..=4
        close(q.cdf(2.0), 0.5);
        close(q.cdf(4.0), 0.75);
        close(q.cdf(6.0), 0.875);
        close(q.cdf(8.0), 0.9375);
        close(q.cdf(10.0), 0.9375);
        close(q.fail(), 0.0625);
        close(report.truncated, 0.0625);
        assert!(report.met);
        assert!((report.deadlines[0].within - 0.75).abs() < 1e-8);
        assert!((report.deadlines[0].timeout - 0.25).abs() < 1e-8);
    }

    #[test]
    fn sequential_actions_convolve_and_failure_compounds() {
        let src = "\
---- MODULE Chain ----
VARIABLE s
Init == s = \"a\"
Go == s = \"a\" /\\ s' = \"b\"
Finish == s = \"b\" /\\ s' = \"c\"
Next == Go \\/ Finish
Spec == Init /\\ [][Next]_s
Done == s = \"c\"
====
";
        let cfg = "\
SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4
DELTAQ Go = det(2)
DELTAQ Finish = det(3)
DELTAQ_TARGET Done
";
        let q = analyze(&load("Chain", src, cfg), 0, 1).unwrap().outcome;
        close(q.cdf(4.0), 0.0);
        close(q.cdf(5.0), 1.0);
        close(q.fail(), 0.0);
        let cfg = "\
SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4
DELTAQ Go = lose(0.25, det(2))
DELTAQ Finish = det(3)
DELTAQ_TARGET Done
DELTAQ_REQUIRE 0.95 BY 5, FAIL <= 0.01
";
        let report = analyze(&load("Chain", src, cfg), 0, 1).unwrap();
        close(report.outcome.cdf(5.0), 0.75);
        close(report.outcome.fail(), 0.25);
        assert!(!report.met);
        assert_eq!(report.exit_code(), 12);
    }

    #[test]
    fn monte_carlo_agrees_with_the_analytic_cdf() {
        let cfg = "\
SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4
DELTAQ Ok = det(2) weight 1
DELTAQ Loop = det(2) weight 1
DELTAQ_TARGET Done
DELTAQ_DEADLINE 2
DELTAQ_DEADLINE 8
";
        let model = load("G", GEO, cfg);
        let report = analyze(&model, 20_000, 1).unwrap();
        let sim = report.simulation.as_ref().unwrap();
        assert!(
            sim.max_abs_cdf_error < 0.02,
            "cdf error {}",
            sim.max_abs_cdf_error
        );
        assert!((sim.success - report.outcome.success()).abs() < 0.02);
        assert!((sim.deadlines[0].within - report.deadlines[0].within).abs() < 0.02);
        assert!((sim.deadlines[1].within - report.deadlines[1].within).abs() < 0.02);
        // deterministic composition: every successful sample that finishes in one step lands on bin 2,
        // and a direct chain of two deterministic actions is covered by the convolution test.
        let race = "\
---- MODULE R ----
VARIABLE s
Init == s = 0
Query == s = 0 /\\ s' = 1
Next == Query
Spec == Init /\\ [][Next]_s
Done == s = 1
====
";
        let cfg = "\
SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 2
DELTAQ Query = first(det(2), det(9))
DELTAQ_TARGET Done
";
        let report = analyze(&load("R", race, cfg), 500, 3).unwrap();
        close(report.outcome.cdf(2.0), 1.0);
        assert_eq!(report.simulation.as_ref().unwrap().max_abs_cdf_error, 0.0);
    }
}
