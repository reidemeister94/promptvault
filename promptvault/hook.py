"""Forward the original UserPromptSubmit command to the native executable."""

import os
from contextlib import suppress

# Claude must still accept prompts while PromptVault is uninstalled.
if __name__ == "__main__":
    with suppress(OSError):
        os.execlp("promptvault", "promptvault", "hook")
