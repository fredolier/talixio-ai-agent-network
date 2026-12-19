# Watching for new resources: the "watch" pack

The team keeps an eye on what appears: `new-models` compares the public lists of models
(OpenRouter's list and models.dev) with what it saw the last time and prints the new models, the
models gone and the prices that moved by 20 % or more. It calls no model and costs nothing but two
downloads. The role `watch/lookout` reads it once a week and proposes route changes, which a person
decides (the improvement notebook, To handle → My agent team in the assistant).

## Set it up

1. Install the pack (`talixio-agent pack install watch`), restart the master.
2. Give the role `watch/lookout` to a child of the master. The last snapshot is kept in
   `~/.talixio-watch` of the user that runs the command.
3. A weekly task on the master, for example on Monday at 07:00: « Create a `watch/lookout` agent
   with the current routes and models in its mission (from GET /api/models), let it run
   `new-models`, and pass me its report. »

The first run only records the lists. From the second, the report says what changed.

## Other resources

- **Hosting**: the `inventory` pack's `cloud-offers` reads the European offers of a Talixio Inventory;
  its `inventory/scout` role compares them with a workload. Give both roles to the same parent to
  have hosting in the weekly note.
- **Providers and prices in depth**: the `catalogue` pack rebuilds the catalogue of providers and
  models from their own pages, with a checker.
