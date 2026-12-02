"""dictation.py's keycode-safe text splitting for wtype under Chromium/Electron."""

import importlib.util
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "shell/tools/dictation.py"
spec = importlib.util.spec_from_file_location("speshell_dictation", SCRIPT)
dictation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dictation)


class TypingRuns(unittest.TestCase):
    def assert_safe(self, text):
        parts = dictation.runs(text)
        expected = " ".join(text.split()) + (" " if text.split() else "")
        self.assertEqual("".join(parts), expected)
        for part in parts:
            self.assertTrue(dictation.keycodes_safe("".join(dict.fromkeys(part))), repr(part))

    def test_single_word_with_13_distinct_letters_splits_before_space(self):
        self.assert_safe("unproblematic")
        self.assert_safe("unpredictably,")

    def test_long_token_exceeding_28_distinct_chars_stays_safe(self):
        self.assert_safe("abcdefghijklmnopqrstuvwxyz0123456789")

    def test_regular_sentence_keeps_words_together(self):
        self.assert_safe("hello world from speshell")


if __name__ == "__main__":
    unittest.main()
