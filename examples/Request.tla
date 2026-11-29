---- MODULE Request ----
(* A client attempts a request up to three times.

   From "send" the client dispatches the request. That one action's ΔQ, in the
   configuration, is a local send delay followed by a race of two servers
   (first-to-finish), either of which may lose the request. If both lose it,
   the dispatch never completes: that failure mass never leaves "send".

   From "wait" the client either accepts the answer or, with a smaller weight,
   decides the attempt has timed out and retries. The third wait gives up.
   Enabled actions are alternatives, chosen with the weights in the
   configuration; they are not themselves a race. Reaching "done" is success. *)

EXTENDS Naturals
VARIABLES phase, tries

vars == <<phase, tries>>

Init == phase = "send" /\ tries = 0

Dispatch == phase = "send" /\ phase' = "wait" /\ UNCHANGED tries
Accept   == phase = "wait"  /\ phase' = "done" /\ UNCHANGED tries
Retry    == phase = "wait"  /\ tries < 2 /\ phase' = "send" /\ tries' = tries + 1
GiveUp   == phase = "wait"  /\ tries = 2 /\ phase' = "gaveUp" /\ UNCHANGED tries

Next == Dispatch \/ Accept \/ Retry \/ GiveUp
Spec == Init /\ [][Next]_vars

TypeOK == phase \in {"send", "wait", "done", "gaveUp"} /\ tries \in 0..2
Done == phase = "done"
====
