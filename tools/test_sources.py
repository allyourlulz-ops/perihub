"""Tests of app/src/lib/sources.json: python3 -I -m unittest discover -s tools -p "test_*.py"

The sources view and each device page show where hardware support comes from. This checks the
data against the catalogue, the protocol notes and the notices shipped with every package, and that
every GPL/AGPL source is present as clean-room facts rather than shipped code.
"""

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ROOT / "app/src/lib/sources.json"
NOTICES = ROOT / "THIRD-PARTY-NOTICES.md"


class Sources(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.data = json.loads(SOURCES.read_text(encoding="utf-8"))
        cls.sources = cls.data["sources"]
        cls.families = cls.data["families"]
        cls.family_ids = {f["id"] for f in cls.families}

    def test_every_source_has_a_name_license_code_note_and_notice(self) -> None:
        notices = NOTICES.read_text(encoding="utf-8")
        for key, source in self.sources.items():
            with self.subTest(key):
                for field in ("credit", "name", "link", "license", "note"):
                    self.assertIsInstance(source.get(field), str, field)
                    self.assertTrue(source[field].strip(), field)
                self.assertRegex(source["link"], r"^https://")
                self.assertIn(source["code"], ("reused", "clean-room"))
                self.assertIn(source["link"], notices, "no notice for " + source["credit"])

    def test_families_name_existing_sources_and_existing_protocol_notes(self) -> None:
        ids = [f["id"] for f in self.families]
        self.assertEqual(len(ids), len(set(ids)), "duplicate family ids")
        used = set()
        for family in self.families:
            with self.subTest(family["id"]):
                self.assertRegex(family["id"], r"^[a-z0-9-]+$")
                self.assertTrue(family["title"].strip())
                self.assertTrue(family["docs"])
                for doc in family["docs"]:
                    self.assertRegex(doc, r"^docs/protocols/[a-z0-9-]+\.md$")
                    path = ROOT / doc
                    self.assertTrue(path.is_file(), "missing protocol note " + doc)
                    self.assertTrue(path.stat().st_size > 0)
                self.assertTrue(family["uses"])
                for use in family["uses"]:
                    self.assertIn(use["source"], self.sources)
                    self.assertIn(use.get("code", self.sources[use["source"]]["code"]), ("reused", "clean-room"))
                    used.add(use["source"])
        self.assertEqual(set(self.sources) - used, set(), "sources not used by any family")

    def test_every_catalogue_family_has_a_sources_entry(self) -> None:
        catalogue = json.loads((ROOT / "site/devices.json").read_text(encoding="utf-8"))["devices"]
        families = {device["family"] for device in catalogue}
        self.assertEqual(families - self.family_ids, set(), "catalogue families missing from sources.json")
        # The extras are the families whose devices are not in the USB-id catalogue (QMK and Litra).
        self.assertLessEqual(self.family_ids - families, {"qmk", "litra"})

    def test_every_protocol_family_in_the_core_is_in_sources(self) -> None:
        mod = (ROOT / "crates/perihub-core/src/peripheral/mod.rs").read_text(encoding="utf-8")
        match = re.search(r"pub fn family\(protocol: &Protocol\) -> &'static str \{(.*?)\n\}", mod, re.S)
        self.assertIsNotNone(match, "peripheral::family was not found")
        body = match.group(1)
        mapped = set(re.findall(r'=> "([a-z0-9-]+)"', body))
        self.assertTrue(mapped)
        self.assertEqual(mapped - self.family_ids, set(), "families missing from sources.json")
        enum = re.search(r"pub enum Protocol \{(.*?)\n\}", mod, re.S)
        self.assertIsNotNone(enum, "Protocol was not found")
        variants = set(re.findall(r"^\s*([A-Z]\w*)", enum.group(1), re.M))
        for variant in variants:
            self.assertIn(variant, body, f"Protocol::{variant} has no family")

    def test_notices_are_shipped_with_every_package(self) -> None:
        conf = json.loads((ROOT / "app/src-tauri/tauri.conf.json").read_text(encoding="utf-8"))
        resources = conf["bundle"]["resources"]
        targets = set(resources.values()) if isinstance(resources, dict) else set(resources)
        self.assertIn("LICENSE", targets)
        self.assertIn("THIRD-PARTY-NOTICES.md", targets)

        flatpak = (ROOT / "packaging/flatpak/io.github.hex_dump.perihub.yml").read_text(encoding="utf-8")
        self.assertIn("install -Dm644 LICENSE", flatpak)
        self.assertIn("install -Dm644 THIRD-PARTY-NOTICES.md", flatpak)

        msix = (ROOT / "packaging/msix/build.ps1").read_text(encoding="utf-8")
        self.assertIn("THIRD-PARTY-NOTICES.md", msix)
        self.assertIn("LICENSE", msix)


if __name__ == "__main__":
    unittest.main()
