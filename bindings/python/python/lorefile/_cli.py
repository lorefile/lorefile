"""The `lorefile` command that `pip install lorefile` puts on the PATH, and `python -m lorefile`: the
program itself, compiled into the package's native file, run with the arguments Python was given."""

import signal
import sys


def main() -> None:
    # Python catches Ctrl+C itself and acts on it only between lines of Python, so a `lorefile serve`
    # running in Rust would never stop: Ctrl+C stops the process again, as for the program itself.
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    from ._lorefile import cli_main

    sys.exit(cli_main(["lorefile", *sys.argv[1:]]))


if __name__ == "__main__":
    main()
