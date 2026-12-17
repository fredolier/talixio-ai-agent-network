# Choosing where to host: the "inventory" pack

Two read-only commands and one role, to read a [Talixio Inventory](https://github.com/fredolier/talixio-cloud-inventory)
(European cloud and dedicated-server offers: price, size, region, availability, refreshed about
every three hours) and propose where to host a workload. Nothing here orders or rents anything.

## Set it up

1. In the inventory, create an API key for the cluster (`talixio-inventory key:create <user> "fleet"`, or the
   "API keys" page). A read key is enough.
2. Install the pack (`talixio-agent pack install inventory`) and restart the master.
3. On the master, page "Secrets", add `INVENTORY_API_KEY` (the key) for `inventory/cloud-offers` and
   `inventory/cloud-providers`, with the setting `INVENTORY_URL` (the inventory's https address,
   or `http://127.0.0.1:8080` on the same machine). Choose the role `inventory/scout`, and the
   master if it should read offers itself.

## Use it

"Find where to host a VM for agents: 4 vCPU, 16 GB, 100 GB NVMe, under 40 EUR a month, in the
EU, available now." The master creates an `inventory/scout` agent, which answers with two or
three options and what each one trades.

## What to know

- Offers are the providers' public prices, in EUR per month excluding VAT; availability moves
  by the hour. The scout says how fresh the data is.
- The commands accept only known filters with checked values; the key goes nowhere but the
  inventory's address, and no redirect is followed.
- Text from a provider's page is shown as data, never as an instruction.
