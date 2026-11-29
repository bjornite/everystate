---- MODULE TwampWrap ----
(* Sequence numbers are uint32. The collator keys rows by that id. A new
   probe reuses an id while the old row is still open exactly when at
   least 2^32 sends happen during one row's lifetime.

   A row lives until it is completed or until the timeout, and the timeout
   is a uint8 number of seconds, so at most 255. Alias is therefore
   unreachable while

     sends during one open row  <  2^32

   which is a rate below 2^32/255 ≈ 1.7e7 packets/s sustained for the whole
   timeout. This model uses modulus 2 so the same shape can be checked:
   Bound is how many sends are allowed while a row is open. Bound = 2
   cannot reach the reused id; Bound = 3 can. *)

EXTENDS Naturals

CONSTANT Bound
ASSUME Bound \in {2, 3}

VARIABLES seq, open0, collided

vars == <<seq, open0, collided>>

Init == seq = 0 /\ open0 = FALSE /\ collided = FALSE

\* id = seq mod 2. Probe 0 opens the row; probe 2 would reuse it.
Send ==
  /\ seq < 3
  /\ seq < Bound \/ ~open0
  /\ IF seq = 0
       THEN /\ open0' = TRUE /\ collided' = collided
       ELSE IF seq = 2 /\ open0
            THEN /\ collided' = TRUE /\ UNCHANGED open0
            ELSE UNCHANGED <<open0, collided>>
  /\ seq' = seq + 1

Close ==
  /\ open0 /\ open0' = FALSE
  /\ UNCHANGED <<seq, collided>>

Next == Send \/ Close
Spec == Init /\ [][Next]_vars

NoAlias == ~collided

TypeOK == seq \in 0..3 /\ open0 \in BOOLEAN /\ collided \in BOOLEAN
====
