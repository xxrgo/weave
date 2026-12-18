import unittest

from checkout import book_shipping, estimate_shipping


class CheckoutTests(unittest.TestCase):
    def test_estimate_is_standard(self):
        self.assertEqual(estimate_shipping(500), 450)
        self.assertEqual(estimate_shipping(501), 525)

    def test_booking_is_priority(self):
        self.assertEqual(book_shipping(500, True), 700)

    def test_denied_before_weighing(self):
        with self.assertRaisesRegex(PermissionError, "ACCOUNT_REQUIRED"):
            book_shipping(0, False)

    def test_invalid_weight_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "WEIGHT_REQUIRED"):
            book_shipping(0, True)


if __name__ == "__main__":
    unittest.main()
