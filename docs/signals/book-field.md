# BookField

Exposes a single field (`price`, `quantity`, `near_price`, or `far_price`) at a
zero-indexed aggregate order book level for one instrument.

- **Feed subscription:** book updates for `instrument`
- **Impulse:** no

## Parameters

| Parameter | Type | Default | Constraints |
| --- | --- | --- | --- |
| `instrument` | `str` | required | Canonical instrument ID |
| `side` | `str` | required | `"bid"` or `"ask"` |
| `field` | `str` | required | `"price"`, `"quantity"`, `"near_price"`, or `"far_price"` |
| `level` | `int` | `0` | Zero-based aggregate book level (`>= 0`) |

## Behavior And Validity

- Starts invalid until the first book update for `instrument`.
- Updates on every book update for `instrument` and emits the selected field at
  aggregate level `level` (`0` is the best level).
- **AMM curve fields (`near_price`, `far_price`):** where a taker of the level
  starts and ends on an AMM pool's curve, before fees; `near_price` at level 0
  is the pool's price. Only UNIV3, UNIV4, and SLIPSTREAM levels carry curve ranges.
- **Invalid when:**
  - The requested `level` does not exist on `side`.
  - `field` is `near_price` or `far_price` and the level has no AMM curve
    range.

## Python Usage

```python
from monte.signals import BookField

best_bid = BookField("KURU2.MONUSDC", side="bid", field="price", level=0)
best_ask_qty = BookField("KURU2.MONUSDC", side="ask", field="quantity", level=0)
```

## FitSignal

See [Fit Signals](fit-signals.md) for what a `FitSignal` is and how it adds
fitting metadata and a stable feature name.

`BookField` has no standalone `FitSignal` wrapper, but it is used as a building
block in:

- [`SpreadFilteredMidpointFitSignal`](fit-signals.md#spreadfilteredmidpointfitsignal)
- [`TopOfBookImbalanceFitSignal`](fit-signals.md#topofbookimbalancefitsignal)

## Related Signals

- [`Midpoint`](midpoint.md), [`Microprice`](microprice.md): top-of-book
  composite prices.
- [`Expression`](expression.md): combine multiple `BookField` signals (for
  example, spread or imbalance).
