import unittest
from check_ui_dependencies import check


class UiDependencies(unittest.TestCase):
    def test_core_can_use_http_and_json(self):
        check([
            {"name": "omnibox-nsh", "dependencies": [{"name": "core-storage"}]},
            {"name": "core-storage", "dependencies": [{"name": "serde_json"}, {"name": "reqwest"}]},
        ])

    def test_renamed_target_and_build_dependencies_are_checked(self):
        for kind in [None, "dev", "build"]:
            for name in ["reqwest", "serde_json"]:
                dep = {"name": name, "rename": "helper", "kind": kind, "target": "cfg(windows)"}
                with self.subTest(dep=dep), self.assertRaisesRegex(ValueError, name):
                    check([{"name": "omnibox-nsh", "dependencies": [dep]}])

    def test_missing_app_fails_closed(self):
        with self.assertRaises(ValueError):
            check([])


if __name__ == "__main__":
    unittest.main()
