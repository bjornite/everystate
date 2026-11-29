---- MODULE TwampLegacy ----
(* Default print format is "legacy", and --print-lost-packets is off.
   main then does not call runCollatorThread, and printStats is only
   called when the format is not legacy. sqa_stats_count_loss is only
   reached from the collator. So in the default mode the loss counter
   and the sample counter stay at 0 for the whole run, including after
   the timeout the help text says "concludes the packet is lost".

   print_lost_packet is never called (the call site is commented out).
   The clockcorrected format prints a header and no rows: nothing writes
   that format. Those are the same fact, stated as counters that cannot
   move. *)

EXTENDS Naturals

VARIABLES phase, losses, samples, lostLines, correctedRows

vars == <<phase, losses, samples, lostLines, correctedRows>>

Init ==
  /\ phase = "running"
  /\ losses = 0 /\ samples = 0
  /\ lostLines = 0 /\ correctedRows = 0

\* Receiver prints one legacy line. It does not touch the stats.
PrintLegacy ==
  /\ phase = "running" /\ phase' = "printed"
  /\ UNCHANGED <<losses, samples, lostLines, correctedRows>>

\* Receiver loop exits because the timeout fired. Still no collator.
Timeout ==
  /\ phase \in {"running", "printed"} /\ phase' = "done"
  /\ UNCHANGED <<losses, samples, lostLines, correctedRows>>

Next == PrintLegacy \/ Timeout
Spec == Init /\ [][Next]_vars

\* Reachable-state facts: these counters have no writer on this path.
LossCounterStuck == losses = 0
SampleCounterStuck == samples = 0
LostLineStuck == lostLines = 0
CorrectedRowStuck == correctedRows = 0

\* The help text's contract: a timeout concludes that the packet is lost,
\* and that conclusion is visible in the loss counter.
TimeoutRecordsLoss == phase = "done" => losses >= 1
====
