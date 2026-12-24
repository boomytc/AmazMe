# Rewind & Checkpoints

Edit and resend messages, rewind conversation turns, fork from replies, switch branches, and restore Git workspace checkpoints.

Conversation history and forks work independently of Git. Workspace checkpoints require a POSIX execution environment. Repository and tree queries run as argument arrays on the session machine. Capture uses a temporary index. Restore runs multiple bounded operations on the same machine, holding a repository lock with a private journal. Cancellation triggers rollback before release, and a failed rollback retains the journal and backup for recovery. Existing pins under `refs/amazme-rewind/` continue to work.
