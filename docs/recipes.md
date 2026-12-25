# Recipes

*Recipes* (`/recipes`) keeps the master recipes of every unit: what the settings are, who changed
them, who approved them, and whether the PLC has the same values.

![A recipe that differs from the PLC](images/recipes.png)

## What a recipe is

In terms of ISA-88 it is a *master recipe* for one unit:

| Part | Contents |
|---|---|
| Header | Name, unit, recipe number in the PLC, product, material number, description |
| Formula | Parameters with value, unit, and a minimum and maximum for whoever edits it |
| Procedure | Operations and phases in order. This only describes the recipe: the PLC program runs the phases |

Name, unit and recipe number are fixed after the first approval. Use *Copy* for another one.

## From draft to approved

```text
draft -> in review -> approved -> replaced (by the next version)
  ^          |            |
  +----------+            +-----> withdrawn
```

- A draft may be incomplete. It can go for approval once every parameter has a value within its
  limits.
- Approving asks for your own password. Somebody who worked on the version cannot approve it,
  unless an engineer turns that rule off under *Settings*. It is always on when the
  [rights page](operating.md) asks for a second person for `recipe.approve`.
- An approved version never changes; the database refuses it too. *New version* starts a draft
  from any earlier version.
- One recipe at a time can be approved for a recipe number of a unit.

The number follows from the change since the last approved version:

| Change | Example |
|---|---|
| Parameters or steps added, removed, or steps in another order | 1.2.0 to 2.0.0 |
| Another value, limit, unit, product or material number | 1.2.0 to 1.3.0 |
| Only texts | 1.2.0 to 1.2.1 |

Every step is in the history of the recipe and in the audit trail, with the values before and after.

## The PLC

Skipper finds recipes in the PLC by their name: parameters (see [parameters.md](parameters.md))
called `Recipe<number>_<name>` in an object `<unit>_Recipes`, such as
`WW200500_Recipes.Recipe01_HeatTemp_SP`. `skipper step7 --parameters` makes them for a program with
standard unit blocks, see [plc-units.md](plc-units.md#parameters).

- **From PLC** makes drafts of what is in the PLC now. When a recipe already exists for that number
  only its values change; texts, limits and procedure stay.
- The list shows for every approved recipe whether the PLC has the same values. *Compare with* puts
  the PLC, or another version, next to the parameters.
- **Put in PLC** makes a [change set](parameter-sets.md) of the values that differ. There you see old
  and new before anything is written. This works in a **simulation environment only**. It is
  refused when the recipe and the PLC do not have the same parameters.

A change set writes value by value, at most 50, and is not a transaction in the PLC. Do not put a
recipe in the PLC while a batch may be starting with it.

## Another environment

Each environment has its own recipes. *Export* saves the approved version of each recipe (or the
newest when none is approved) of the chosen unit, or of all units, as a file. *Import* makes drafts
of it: approval is per environment. Recipes that somebody is working on are left alone.

## Rights

`recipe.edit`, `recipe.approve` and `recipe.download` on `/rights`. Supervisors and engineers have
them, operators do not until they get them. A change set also needs the role supervisor or engineer
unless a rule for the parameter says otherwise. Everyone who can log in may look.

## Database and API

The tables `recipe`, `recipe_version`, `recipe_event` and `recipe_setting` are in the configuration
database and are made at first use. The routes are listed in
[`recipes.rs`](../apps/skipper-runtime/src/recipes.rs).
