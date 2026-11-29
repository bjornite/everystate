---- MODULE TwampAccount ----
(* Accounting for one session of getCUJO/twamp-light (commit fcda9cb), one
   target, two probes.

   This is the client collator and the receiver stop condition, not the
   bytes on the wire. The reflector in this repository is stateless and
   copies the sender sequence (RFC 5357 Appendix I), so a reply's
   correlation id is the probe id. The network may drop a reply, deliver
   it once, or deliver one extra copy.

   What the implementation keeps between packets, and what this model keeps:
     collator_started, the sender's next index, received_packets (one per
     datagram, duplicates included), the open collator rows in insertion
     order, and whether sending has finished.
   The reflector keeps nothing.

   Expire stands for "the oldest open row is incomplete and its age is
   already past the timeout". It is enabled whenever the code's check
   would be: the observation queue is empty (folding is atomic with Read
   here) and the row is not complete. Reaching it means some delay
   exceeded the timeout; the timing section of the report says which one.

   Each action names the function it stands for. *)

EXTENDS Naturals, Sequences

CONSTANTS FixLate, FixDup, FixStartup, AllowStale

ASSUME FixLate \in BOOLEAN /\ FixDup \in BOOLEAN /\ FixStartup \in BOOLEAN
       /\ AllowStale \in BOOLEAN

Probes == {0, 1}

VARIABLES
  collatorOn,     \* Client::collator_started
  stopped,        \* Client::collator_finished
  nextIdx,        \* runSenderThread's index
  sendingDone,    \* sending_completed != 0
  recvCount,      \* received_packets
  receiverDone,   \* runReceiverThread has left its loop
  gaveUp,         \* it left because the session timeout fired, not because the count was met
  status,         \* per-probe collator state
  copies,         \* replies the reflector has emitted (0..2)
  reads,          \* of those, how many recvmsg has returned
  recorded,       \* a CLIENT_SEND observation was folded
  order           \* open rows, oldest at the head. Client::raw_data_list

vars == <<collatorOn, stopped, nextIdx, sendingDone, recvCount, receiverDone,
          gaveUp, status, copies, reads, recorded, order>>

Init ==
  /\ collatorOn = FALSE /\ stopped = FALSE
  /\ nextIdx = 0 /\ sendingDone = FALSE
  /\ recvCount = 0 /\ receiverDone = FALSE /\ gaveUp = FALSE
  /\ status = [p \in Probes |-> "unsent"]
  /\ copies = [p \in Probes |-> 0]
  /\ reads = [p \in Probes |-> 0]
  /\ recorded = [p \in Probes |-> FALSE]
  /\ order = <<>>

\* runCollatorThread sets collator_started before it reads the queue.
StartCollator ==
  /\ ~collatorOn
  /\ collatorOn' = TRUE
  /\ UNCHANGED <<stopped, nextIdx, sendingDone, recvCount, receiverDone, gaveUp,
                 status, copies, reads, recorded, order>>

\* runSenderThread. stale = TRUE is a read of collator_started that still
\* sees 0 after the write (the flag is a plain int, not atomic, and the
\* sender does not take the observation-list mutex to read it).
\* stale = FALSE and collatorOn = FALSE is a send that happens before
\* runCollatorThread, which main starts the sender thread before calling.
Send(p, stale) ==
  /\ nextIdx = p
  /\ stale => (AllowStale /\ collatorOn /\ ~FixStartup)
  /\ ~stale => (collatorOn \/ ~FixStartup)
  /\ IF collatorOn /\ ~stale
       THEN /\ status' = [status EXCEPT ![p] = "send"]
            /\ order' = Append(order, p)
            /\ recorded' = [recorded EXCEPT ![p] = TRUE]
       ELSE /\ status' = [status EXCEPT ![p] = "skipped"]
            /\ UNCHANGED <<order, recorded>>
  /\ nextIdx' = p + 1
  /\ sendingDone' = (p = 1)
  /\ UNCHANGED <<collatorOn, stopped, recvCount, receiverDone, gaveUp, copies, reads>>

\* Server::handleTestPacket, stateless: every arrival is reflected, and a
\* second arrival of the same probe (a duplicate on the forward path, or a
\* duplicate we inject on the return path) is a second reply. FixDup keeps
\* a single copy, which is what a receiver that suppressed duplicates would see.
Emit(p) ==
  /\ status[p] # "unsent"
  /\ copies[p] < (IF FixDup THEN 1 ELSE 2)
  /\ copies' = [copies EXCEPT ![p] = @ + 1]
  /\ UNCHANGED <<collatorOn, stopped, nextIdx, sendingDone, recvCount, receiverDone,
                 gaveUp, status, reads, recorded, order>>

\* awaitAndHandleResponse reads one datagram and returns. The loop in
\* runReceiverThread then rechecks received_packets < sent_packets.
\* handleReflectorPacket always does received_packets++. It does not look
\* at whether this sequence was seen before.
\* Folding matches process_observation: an unknown id creates a new row.
Read(p) ==
  /\ ~receiverDone
  /\ copies[p] > reads[p]
  /\ reads' = [reads EXCEPT ![p] = @ + 1]
  /\ recvCount' = recvCount + 1
  /\ receiverDone' = sendingDone /\ recvCount + 1 >= nextIdx
  /\ IF ~collatorOn \/ stopped
       THEN UNCHANGED <<status, order>>
       ELSE IF status[p] = "send"
            THEN /\ status' = [status EXCEPT ![p] = "both"]
                 /\ UNCHANGED order
            ELSE IF status[p] = "skipped"
                 THEN /\ status' = [status EXCEPT ![p] = "reply"]
                      /\ order' = Append(order, p)
                 ELSE IF status[p] \in {"answered", "lost"} /\ ~FixLate
                      THEN /\ status' = [status EXCEPT ![p] =
                                 IF status[p] = "answered" THEN "ghostA" ELSE "ghostL"]
                           /\ order' = Append(order, p)
                      ELSE UNCHANGED <<status, order>>
  /\ UNCHANGED <<collatorOn, stopped, nextIdx, sendingDone, gaveUp, copies, recorded>>

\* check_if_oldest_packet_should_be_processed, the complete branch.
\* aggregateRawData records one RTT sample and pops the row.
Pop ==
  /\ ~stopped
  /\ order # <<>>
  /\ LET p == Head(order)
     IN /\ status[p] = "both"
        /\ status' = [status EXCEPT ![p] = "answered"]
        /\ order' = Tail(order)
        /\ UNCHANGED <<collatorOn, stopped, nextIdx, sendingDone, recvCount,
                       receiverDone, gaveUp, copies, reads, recorded>>

\* The same function, the timeout branch. A complete row is not expired:
\* the code pops it through the complete disjunct instead.
\* A ghost row has no CLIENT_SEND (that observation was consumed with the
\* first row), so it can never become "both". It expires as a second loss.
Expire ==
  /\ ~stopped
  /\ order # <<>>
  /\ LET p == Head(order)
     IN /\ status[p] \in {"send", "reply", "ghostA", "ghostL"}
        /\ status' = [status EXCEPT ![p] =
             IF status[p] = "ghostA" THEN "ansLoss"
             ELSE IF status[p] = "ghostL" THEN "loss2"
             ELSE "lost"]
        /\ order' = Tail(order)
        /\ UNCHANGED <<collatorOn, stopped, nextIdx, sendingDone, recvCount,
                       receiverDone, gaveUp, copies, reads, recorded>>

\* The receiver loop's other exit: time(nullptr) - sending_completed >= timeout.
\* This is the session timeout, not a per-row timeout (that is Expire).
GiveUp ==
  /\ sendingDone
  /\ ~receiverDone
  /\ receiverDone' = TRUE
  /\ gaveUp' = TRUE
  /\ UNCHANGED <<collatorOn, stopped, nextIdx, sendingDone, recvCount, status,
                 copies, reads, recorded, order>>

\* check_if_oldest sets collator_finished when the deque is empty and
\* sending has finished. It does not look at probes that never had a row.
Finish ==
  /\ collatorOn
  /\ ~stopped
  /\ order = <<>>
  /\ sendingDone
  /\ stopped' = TRUE
  /\ UNCHANGED <<collatorOn, nextIdx, sendingDone, recvCount, receiverDone, gaveUp,
                 status, copies, reads, recorded, order>>

Next ==
  \/ StartCollator
  \/ \E p \in Probes : \E stale \in BOOLEAN : Send(p, stale)
  \/ \E p \in Probes : Emit(p)
  \/ \E p \in Probes : Read(p)
  \/ Pop
  \/ Expire
  \/ GiveUp
  \/ Finish

Spec == Init /\ [][Next]_vars

FairSpec ==
  /\ Spec
  /\ WF_vars(StartCollator)
  /\ WF_vars(Send(0, FALSE) \/ Send(0, TRUE))
  /\ WF_vars(Send(1, FALSE) \/ Send(1, TRUE))
  /\ WF_vars(Expire)
  /\ WF_vars(Pop)
  /\ WF_vars(Finish)
  /\ WF_vars(GiveUp)

OpenStatus(s) == s \in {"send", "both", "reply", "ghostA", "ghostL"}

TypeOK ==
  /\ collatorOn \in BOOLEAN /\ stopped \in BOOLEAN
  /\ nextIdx \in 0..2 /\ sendingDone \in BOOLEAN
  /\ recvCount \in 0..4 /\ receiverDone \in BOOLEAN /\ gaveUp \in BOOLEAN
  /\ status \in [Probes -> {"unsent", "skipped", "send", "both", "reply",
                            "answered", "lost", "ghostA", "ghostL", "ansLoss", "loss2"}]
  /\ copies \in [Probes -> 0..2] /\ reads \in [Probes -> 0..2]
  /\ recorded \in [Probes -> BOOLEAN]
  /\ order \in Seq(Probes) /\ Len(order) <= 2
  /\ \A p \in Probes : reads[p] <= copies[p]

\* A row is open exactly when it sits in the deque. Model sanity.
RowMatch ==
  \A p \in Probes :
    OpenStatus(status[p]) <=> \E i \in 1..Len(order) : order[i] = p

\* The receiver loop is `sending_completed == 0 || (received < sent && ...)`,
\* so it cannot leave before the sender has finished.
StopAfterSend == receiverDone => sendingDone

\* ---- contract, as invariants (these are what the bug configs check) ----

\* A popped row is one sample or one loss, never both, and never two losses.
NoDoubleCount == \A p \in Probes : status[p] \notin {"ansLoss", "loss2"}

\* A loss record was produced from a row that had CLIENT_SEND. A reply-only
\* row (the send observation was never recorded) is not an honest loss.
HonestLoss ==
  \A p \in Probes : status[p] \in {"lost", "loss2"} => recorded[p]

\* Once the collator has exited, every probe that was sent has one record.
Classified ==
  stopped =>
    \A p \in Probes : status[p] \in {"answered", "lost", "ansLoss", "loss2"}

\* An answer was a real reply folded into a row that had CLIENT_SEND.
AnsweredHasReply ==
  \A p \in Probes :
    status[p] \in {"answered", "ansLoss"} => reads[p] >= 1 /\ recorded[p]

\* The receiver stopped because the datagram count was met, not because the
\* session timed out, and some probe was never read even though a reply for
\* it exists. Duplicates of another probe filled received_packets.
NoStolen ==
  \A p \in Probes :
    ~(receiverDone /\ ~gaveUp /\ status[p] = "lost"
      /\ reads[p] = 0 /\ copies[p] > 0)

EventuallyDone == <>stopped
====
