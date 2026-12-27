# Paired clients may read a server directly, and SSH stays

This changes [0001](0001-ssh-is-the-only-connection.md). Once paired with a one-time code, a client may read a server over the local network or a tailnet. SSH stays for installing and for running commands. An SSH login can wait for an agent that nobody unlocked, just when a laptop's lid opens, and many people who own a second computer never made an SSH key.

- The server listens only while a client is paired or a code can still be used, and hangs up on any address that is neither private nor Tailscale's.
- Noise, from the `snow` crate, encrypts everything and proves both sides' keys. Someone without the server's public key, which only the code tells, gets no byte back.
- The server reads nothing from a client after the handshake. So a client can watch, and can't run or change anything.

TLS would bring certificates that nobody here would check. The cost is an open port on paired computers, about twenty crates, and a cryptography crate without a formal audit. Someone on the same network can fill the 32 connections and so keep clients out, but not get in.
