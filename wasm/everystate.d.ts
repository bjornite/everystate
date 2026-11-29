export interface CheckInput {
  /** Name of the root module. */
  root: string;
  /** Module sources by module name (the root and any modules it EXTENDS/INSTANCEs that are not bundled). */
  modules: Record<string, string>;
  /** Contents of the TLC configuration (.cfg) file. */
  config: string;
  /** Check for deadlock (default: true unless the config says CHECK_DEADLOCK FALSE). */
  deadlock?: boolean;
  /**
   * Random simulation (TLC's `-simulate`) instead of exhaustive checking: generate random behaviours
   * and check each of them. For models too large to enumerate; `status: 'ok'` then only means that no
   * generated behaviour violates a property. `true` uses the defaults.
   */
  simulate?: boolean | SimulateOptions;
  /** Receives output of Print/PrintT. */
  print?: (line: string) => void;
}
export interface SimulateOptions {
  /** Number of behaviours to generate (default 1000; a run is always bounded). */
  traces?: number;
  /** Maximal number of steps of a behaviour (default 100, as TLC's `-depth`). */
  depth?: number;
  /** Seed of the random choices; the same seed repeats the run. Default: taken from the clock. */
  seed?: number;
  /** A second number mixed into the seed (TLC's `-aril`, default 0). */
  aril?: number;
}
export interface TraceStep { action: { name: string } | null; state: string[] }
export interface CheckResult {
  status: 'ok' | 'invariant' | 'invariant-init' | 'deadlock' | 'action-property' | 'implied-init' | 'liveness' | 'error' | 'assumption' | 'incomplete' | 'init-error';
  name?: string;
  message?: string;
  code?: number;
  /** States generated. In a simulation: the initial states plus every successor computed. */
  generated: number;
  /** Distinct states found (-1 in a simulation, which does not count them). */
  distinct: number;
  /** States left unexplored (-1 in a simulation). */
  queue: number;
  /** Depth of the search. In a simulation: the number of states of the longest behaviour. */
  depth: number;
  /** Present, with the three fields below, when the result comes from a simulation. */
  mode?: 'simulate';
  /** Simulation: behaviours generated (including the one that ended in an error). */
  traces?: number;
  /** Simulation: the seed used; pass it as `simulate.seed` to repeat the run. */
  seed?: number;
  aril?: number;
  /** liveness: index (0-based) of the state the lasso returns to; -1 = stuttering */
  loopTo?: number;
  loopAction?: { name: string } | null;
  trace?: TraceStep[];
}
export class TlaError extends Error { kind: string }
export function init(source?: WebAssembly.Module | BufferSource | Response | Promise<Response>): Promise<WebAssembly.Module>;
export function check(input: CheckInput): { result: CheckResult; model: { vars: { name: string }[] } };
export function fmt(value: unknown): string;
/** Under Node: runs `check` in a worker thread with a `stackSizeMb` call stack (default 256). */
export function checkAsync(input: CheckInput, options?: { stackSizeMb?: number }): Promise<{ result: CheckResult; model: { vars: { name: string }[] } }>;

/** One recorded step of the real system. Other keys (timestamps, messages) are ignored. */
export interface Observation {
  /** Name of the spec action that happened. Omit it to allow any action. */
  action?: string | null;
  /** The action's arguments: in order, or by parameter name. */
  params?: unknown[] | Record<string, unknown>;
  /** Values of some or all spec variables after the step. Variables left out are unconstrained. */
  state?: Record<string, unknown>;
  [key: string]: unknown;
}
export interface ConformInput {
  root: string;
  modules: Record<string, string>;
  config: string;
  /** JSON Lines text, the text of a JSON array, or the observations themselves. */
  trace: string | Observation[];
  /** Up to this many unlogged steps may happen before each observation (default 0). */
  hidden?: number;
  /** An observation without an action may also be a snapshot of an unchanged state (default false). */
  stutter?: boolean;
  /** Include one full-state behaviour of the spec that matches the trace. */
  behavior?: boolean;
  /** Apply the CONSTRAINT bounds of the configuration (default true). */
  constraints?: boolean;
  /** Stop when more than this many spec states are consistent with the trace (default 100000). */
  limit?: number;
  print?: (line: string) => void;
}
export interface ConformResult {
  /** `conforms`; `mismatch`: an observation the spec does not allow; `invariant`: the recorded behaviour
   *  is allowed by the spec but violates an invariant of the configuration; `limit`: no verdict;
   *  `trace-error`: the trace is malformed. */
  status: 'conforms' | 'mismatch' | 'invariant' | 'limit' | 'trace-error' | 'assumption' | 'error';
  message?: string;
  /** invariant: its name */
  name?: string;
  /** Trace line (for an array of objects: 1-based element position) of the failing observation. */
  line?: number;
  observations: number;
  /** Trace entries without `action` and `state`. */
  ignored: number;
  matched: number;
  /** Number of spec states consistent with the matched observations. */
  candidates: number;
  /** `index` is the 1-based position among the observations. */
  failed?: { index: number; line: number; observation: Observation };
  lastMatched?: { index: number; line: number; candidates: number } | null;
  /** mismatch: the observed variables before the failing step (JSON form of the spec's values). */
  before?: Record<string, unknown>[];
  /** mismatch: the closest steps the spec allows, and how they differ from the observation. */
  nearest?: { action: string | null; differs: { var: string; observed: unknown; expected: unknown }[] }[];
  /** mismatch: the steps the spec allows at that point, with the observed variables after each. */
  enabled?: { action: string; produces: Record<string, unknown>; matchesState: boolean }[];
  enabledMore?: number;
  hints?: string[];
  notes?: string[];
  vars?: string[];
  /** One behaviour of the spec that matches the trace; values are TLA+ text. */
  behavior?: { line: number | null; action: string | null; state: Record<string, string> }[];
}
/** Checks that a recorded run is a behaviour of the specification. Throws `TlaError` if the spec or config does not parse. */
export function conform(input: ConformInput): ConformResult;

export interface PlusCalOptions {
  /** Fairness of the generated Spec: `wf`/`sf` (of each process), `wfNext` (of Next) or `nof` (none). */
  fairness?: 'wf' | 'sf' | 'wfNext' | 'nof';
  /** Add missing labels (required when the algorithm has some labels but not all it needs). */
  label?: boolean;
  /** Prefix of added labels (default `Lbl_`). */
  labelRoot?: string;
  /** Translate for checking termination: the default fairness becomes `wf`. */
  termination?: boolean;
  /** Do not add the disjunct that allows stuttering after termination. */
  noDoneDisjunct?: boolean;
  /** Preferred width of the generated lines (default 78, at least 60). */
  lineWidth?: number;
  /** Translate as an earlier PlusCal version did (e.g. `'1.4'`). */
  version?: string;
}
export interface PlusCalTranslation {
  /** The text of the module with the new translation (lines end with "\n"), or null if the translation failed. */
  output: string | null;
  /** Why the translation failed (the translator's error messages, with line and column). */
  errors: string[];
  /** Everything the translator printed. */
  messages: string[];
}
/**
 * Translates the PlusCal algorithm in the text of a module to TLA+ between its BEGIN TRANSLATION and
 * END TRANSLATION lines (added after the algorithm if missing), with the output of `java pcal.trans`.
 * `options` are the translator's command-line options (`['-wf', '-termination']`) or their object form.
 * Pure: no file is read or written (so no .cfg and no .old file).
 */
export function translatePlusCal(source: string, options?: string[] | PlusCalOptions): PlusCalTranslation;

/** A time on the discrete grid and the probability of having reached the target by then. */
export interface DeltaQDeadline {
  t: number;
  /** P(reach a target state by t). */
  within: number;
  /** P(not reached by t), including late success, failure and paths cut off by unrolling. */
  timeout: number;
}
export interface DeltaQQuantile { p: number; t: number | null }
export interface DeltaQAction {
  name: string;
  annotated: boolean;
  weight: number;
  failure: number;
  source: string;
}
export interface DeltaQMilestone { p: number; by: number; actual: number; met: boolean }
export interface DeltaQRequirement {
  met: boolean;
  milestones: DeltaQMilestone[];
  /** `null` when the requirement does not bound failure. */
  failAtMost: number | null;
  failure: number;
  failureMet: boolean;
}
export interface DeltaQSimulation {
  traces: number;
  seed: number;
  success: number;
  failure: number;
  tail: number;
  deadlines: DeltaQDeadline[];
  /** Largest absolute gap between the sampled CDF and the analytic CDF, over the grid. */
  maxAbsCdfError: number;
}
export interface DeltaQResult {
  /** `ok`: every timeliness requirement is met, or none was asked. `requirement`: one is not. `error`: the query could not be run. */
  status: 'ok' | 'requirement' | 'error' | 'setup-error';
  met?: boolean;
  /** 0 when met, 12 when a requirement is not. */
  code?: number;
  message?: string;
  targets?: string[];
  dt?: number;
  /** Last time the grid represents. */
  horizon?: number;
  bins?: number;
  unroll?: number;
  states?: number;
  initial?: number;
  /** P(eventually reach a target), including completions past the horizon. */
  success?: number;
  /** P(never reach a target). Includes paths cut off by unrolling. */
  failure?: number;
  /** Part of `failure` that was still able to reach a target when unrolling stopped. */
  truncated?: number;
  /** P(reach a target after the last grid point). Counts as success, and as a miss for every deadline on the grid. */
  tail?: number;
  /** P(reach a target at a represented grid point). */
  onGrid?: number;
  deadlines?: DeltaQDeadline[];
  quantiles?: DeltaQQuantile[];
  /** Probability of completing at time `i * dt`. */
  pmf?: number[];
  actions?: DeltaQAction[];
  requirement?: DeltaQRequirement | null;
  simulation?: DeltaQSimulation | null;
  warnings?: string[];
  /** The text report. */
  report?: string;
}
export interface DeltaQInput {
  root: string;
  modules: Record<string, string>;
  config: string;
  /** Monte Carlo behaviours. Omit or 0 for the analytic result only. */
  traces?: number;
  /** Seed of `traces` (default 1). The same seed repeats the sample. */
  seed?: number;
  print?: (line: string) => void;
}
/**
 * The ΔQ of the time to reach a `DELTAQ_TARGET` state, from the annotations in the configuration.
 * Throws `TlaError` if the specification or the configuration does not parse.
 */
export function deltaq(input: DeltaQInput): DeltaQResult;
