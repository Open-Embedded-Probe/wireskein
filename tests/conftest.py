"""What every test runs with."""

import os

# a device that fails in a test (a stand-in's, on purpose) leaves no report in the user's folder
os.environ.setdefault("WIRESKEIN_REPORTS", "off")
