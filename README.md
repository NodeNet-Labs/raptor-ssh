# Raptor SSH

Raptor SSH is an application built to handle ssh keys from password managers. It allows to add custom names for ssh keys, host details, hostnames, port, and other customization from ssh config files. It will then auto create a config file which can be imported into your main ssh config. The goal of the application is to get around the issue of too many auth requests when using password managers as the ssh agent with many keys.

Handling different ssh keys should not feel like a task, and the app helps with that. Only the public keys are ever used and are read from the socket directly, no CLI is needed for a password manager.