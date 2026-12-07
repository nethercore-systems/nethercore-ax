import unittest

from merged_issue import PROJECT, done_card


class MergedIssue(unittest.TestCase):
    def test_only_the_current_pr_closure_moves_an_existing_ax_card(self):
        issue = {"stateReason": "COMPLETED", "closedAt": "now", "timelineItems": {"nodes": []},
                 "projectItems": {"nodes": [{"id": "card", "project": {"id": PROJECT}}]}}
        for closer in [None, {}, {"merged": False}, {"merged": True}]:
            with self.subTest(closer=closer):
                issue["timelineItems"]["nodes"] = [{"createdAt": "now", "closer": closer}]
                self.assertEqual(done_card(issue, "now"), "card" if closer == {"merged": True} else None)
        self.assertIsNone(done_card(issue, "earlier"))
        self.assertIsNone(done_card(dict(issue, stateReason="NOT_PLANNED"), "now"))
        self.assertIsNone(done_card(dict(issue, closedAt=None), "now"))
        # A previous merged closure must not qualify a later delivery.
        issue["timelineItems"]["nodes"][0]["createdAt"] = "earlier"
        with self.assertRaises(ValueError):
            done_card(issue, "now")
        issue["timelineItems"]["nodes"][0]["createdAt"] = "now"
        issue["projectItems"]["nodes"][0]["project"]["id"] = "another board"
        self.assertIsNone(done_card(issue, "now"))
        issue["timelineItems"]["nodes"] = []
        with self.assertRaises(ValueError):
            done_card(issue, "now")
