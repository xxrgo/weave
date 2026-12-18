import unittest

from batches import labels, manifest, pack


class BatchTests(unittest.TestCase):
    def test_manifest_tracks_consecutive_stops(self):
        route = ["Elm", "Elm", "Pine", "Elm"]
        for indexed in (False, True):
            self.assertEqual(labels(route, indexed), route)
            self.assertEqual(manifest(route, indexed), (["Elm", "Pine", "Elm"], [2, 1, 1]))

    def test_marks_can_change_while_the_labels_stay_fixed(self):
        route = ["Elm", "Elm", "Pine", "Elm"]
        self.assertEqual(pack(route, False)[1], [2, 1, 1])
        self.assertEqual(pack(route, True)[1], [2, 3, 4])
        self.assertEqual(labels(route, False), labels(route, True))

    def test_empty_and_one_pass_routes(self):
        for indexed in (False, True):
            self.assertEqual(manifest(iter(()), indexed), ([], []))
            self.assertEqual(labels(iter(()), indexed), [])
            self.assertEqual(manifest(iter(["Oak", "Oak"]), indexed), (["Oak"], [2]))


if __name__ == "__main__":
    unittest.main()
