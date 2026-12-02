# Backend

The backend is written in Rust and connects directly to the socket (UnixStream for Unix like linux, macOS) and retrieves a list of public keys to be configured. There is a known list of paths for password managers by default and custom paths with their names can be configured which is saved as JSON files using serde. Only the keys currently found on the list of socket paths are available to be configured through the app if not configured already, but all keys that have been configured show up, the offline keys come from the JSON file while online is loaded from socket and cross referenced from JSON.

The sha2 and base64 crates are also used.

# Frontend

The frontend should be extremely simple. A simple card component displaying the key, which socket (with the socket title) it came from, with the host, hostname, port, and comment (optionally) showing.

Clicking on the card should open up a modal to edit these settings and then also display the public key in the card so you can reference if the password manager doesn't show comments on the keys.


# Config File

The config file should be auto generated for each of the keys in ~/.ssh/raptor-ssh/config and the public keys should go in the ~/.ssh/raptor-ssh/keys/ directory with the name the user uses converted to kebab-case.