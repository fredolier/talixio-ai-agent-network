import invoice

assert invoice.total([(2, 1000)], 20) == (2000, 400, 2400)
assert invoice.total([(1, 10000)], 20, 10) == (9000, 1800, 10800), "the VAT follows the discount"
assert invoice.total([(1, 1003)], 20) == (1003, 201, 1204), "200.6 cents are 201"
print("all passed")
