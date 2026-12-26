# Paired clients connect directly, and SSH stays

This replaces [0001](0001-ssh-is-the-only-connection.md). A client may connect straight to a server over the local network or a tailnet once the user has paired them with a one-time code. SSH stays for installing `spo2`, for running commands and as the way in when a direct connection fails. We changed our minds because a login can be refused, or wait for an agent that nobody unlocks, just when a laptop's lid opens, and because many people who own a second computer have never made an SSH key.

A listener needs its own security, so it does as little as it can:

- It listens only while a client is paired or a code is pending, and only on Tailscale and private addresses. On a virtual machine it leaves out the private network unless the user allows it, as a provider may put other customers there.
- Each side has its own key, and Noise encrypts and authenticates everything. We use the `snow` crate at an exact version rather than write any of that. A stranger who doesn't have this server's public key gets no byte back.
- A paired client can watch and nothing else. It can't run a command, change a setting or pair another client.

We considered TLS, which brings certificates that nobody here would check, and an SSH library, which brings logins and a shell we would have to take away again. We don't offer relays or discovery: a client connects to the addresses in the code and those the server reports later.

The cost is a port that is open on some computers, about twenty more crates in `spo2`, and a cryptography crate that says it has had no formal audit.
