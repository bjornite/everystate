---- MODULE TwampSize ----
(* Client CLI accepts payload lengths 42..1473 (main_client.cpp).
   The server receive buffer is sizeof(ClientPacket) = TST_PKT_SIZE = 1472
   (packets.h). A longer datagram is MSG_TRUNC and is not reflected
   (Server::listen), which breaks the "reply to every test packet" rule
   in RFC 5357 §4.2.1 for a length the client itself will send.

   The reflector header the code builds is 42 bytes and the client's
   minimum payload is 42, so a CLI packet is long enough to carry it.
   RFC 5357's unauthenticated header is 41 bytes plus padding; the extra
   byte is the Sender TOS octet this implementation always writes. *)

EXTENDS Naturals

VARIABLE len

vars == <<len>>

MinPayload == 42
MaxPayload == 1473
ServerBuffer == 1472
Header == 42

Init == len = ServerBuffer
\* The one length the client allows and the server cannot reflect.
Next == len = ServerBuffer /\ len' = MaxPayload
Spec == Init /\ [][Next]_vars

Reflected == len <= ServerBuffer
HeaderFits == MinPayload >= Header
====
