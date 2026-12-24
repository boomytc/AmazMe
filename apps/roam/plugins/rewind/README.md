# Rewind & Checkpoints

Edit and resend messages, rewind conversation turns, fork from replies, switch branches, and restore Git workspace checkpoints.

Conversation history and forks work independently of Git. Workspace checkpoints require a POSIX execution environment. Repository and tree queries run as argument arrays on the session machine. Capture and restore keep the temporary index, locks and file identity checks in a single remote script. Existing pins under `refs/amazme-rewind/` continue to work.
