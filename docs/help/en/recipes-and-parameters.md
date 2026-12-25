# Recipes and parameters
<!-- screens: /recipes /parameters /parameter-sets -->

| Page | For |
|---|---|
| *Recipes* (`/recipes`) | the settings per product, with approval |
| *Parameters* (`/parameters`) | the settings of the plant in the PLC: a daily backup and what changed |
| *Change sets* (`/parameter-sets`) | changing several parameters in one go |

## Changing a recipe

![A recipe that differs from the PLC](../../images/recipes.png)

1. Choose the recipe and click **New version**. You get a draft; the approved version stays as it is.
2. Change the values. Each has to be within its limits.
3. Click **Submit for approval**.
4. Somebody else opens it and clicks **Approve**, with their own password. Whoever worked on it cannot
   approve it, unless an engineer has turned that rule off.

The list shows for each approved recipe whether the PLC has the same values. **Compare with** puts the
PLC or another version beside it.

> **Put in PLC** works in a simulation environment only. For the real plant the values still have to
> go into the PLC in the way you are used to.

## What changed in the PLC?

*Parameters* reads the settings every day and keeps them. Under **Differences** you see each value
that differs from the previous backup, and whether it was changed through Skipper or outside it, for
example with STEP 7.

Skipper never writes a backup back to the PLC by itself.

## Changing several parameters

1. Open *Change sets*, choose the parameters, and fill in the new values and a reason.
2. **Make preview** reads the present values. Nothing is written yet.
3. Check the list and click **Execute this set**.

Skipper writes them one by one and reads each value back. It stops at the first problem. What was
already written stays changed, so read the result.

More: [Recipes](../../recipes.md) · [Parameters](../../parameters.md) ·
[Change sets](../../parameter-sets.md).
