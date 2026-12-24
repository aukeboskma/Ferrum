"""Functions that scripts share: `from shared.Dosing import dose`.

Part of the script host, see scripthost.py. Every script with the trigger "shared" is a module
in the package `shared`. It runs at the first import, and has the same functions as a script,
but no `me` and no `state`: give what it needs along.
"""

import importlib.machinery as _machinery
import sys

_PACKAGE = "shared"
# Name of the module, with its code or why that does not compile.
_shared = {}


class _SharedModules:
    @staticmethod
    def find_spec(name, path=None, target=None):
        if name == _PACKAGE:
            return _machinery.ModuleSpec(name, _SharedModules, is_package=True)
        if name in _shared:
            return _machinery.ModuleSpec(name, _SharedModules)
        return None

    @staticmethod
    def create_module(spec):
        return None

    @staticmethod
    def exec_module(module):
        code = _shared.get(module.__name__)
        if isinstance(code, str):
            raise ImportError(f"{module.__name__} does not compile: {code}")
        if code:
            module.__dict__.update(_tools())
            exec(code, module.__dict__)


sys.meta_path.insert(0, _SharedModules)


def _share(script_id, code):
    _shared[script_id] = code
