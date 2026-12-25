# Berekeningen en scripts
<!-- screens: /calc -->

## Wat heb je nodig?

| Je wilt | Gebruik |
|---|---|
| een waarde uit andere waarden, zoals verbruik per uur | een **formule** |
| weten hoe vaak en hoe lang iets gebeurde | een formule met [gebeurtenissen](events.md) |
| iets doen als een waarde verandert | een **script** |
| veiligheid, of een reactie binnen een seconde | de **PLC**, niet Skipper |

## Een formule

1. Klik in de [trendtool](trends.md) op **Formule…** en typ bijvoorbeeld `avg(PA100100.Power, 1h)`. Je
   ziet de lijn meteen.
2. Klopt hij? Open dan **Bewaren als tag**, geef een naam en sla hem op.
3. Deploy. Vanaf dan berekent en bewaart Skipper de waarde doorlopend.

![Een formule naast gemeten waarden](../../images/calculation-trend.png)

| Formule | Geeft |
|---|---|
| `avg(tag, 10m)` | het gemiddelde van de laatste 10 minuten |
| `total(tag, 8h)` | de hoeveelheid uit een debiet per uur |
| `increase(tag, day)` | hoeveel een teller vandaag is opgelopen |
| `hours(tag, week)` | hoeveel uur iets deze week aan was |
| `ago(tag, 1h)` | de waarde van een uur geleden |

*Berekende waarden* (`/calc`) toont ze allemaal. **Verleden berekenen…** vult ook de tijd in van voordat
je de formule maakte.

## Een script

Een script is een stukje Python bij een template. Elk object van die template voert het uit: op een
interval, als een waarde verandert, of op een tijdstip.

```python
if me.Running and me.Flow < 0.5:
    me.Warning = True
```

`me` is het object zelf. `tag('TA100100.Level')` leest een ander object.

![De scripteditor](../../images/script-editor.png)

**Wat kan een script?** boven de editor toont alle functies. Een script dat fout gaat, staat op de pagina
*Systeem* (`/system`), met de regel die fout ging. Een script dat blijft hangen, gaat uit tot de volgende
deploy.

Een tag heeft geen PLC nodig: met **+ Eigen tag** op de template maak je er een die Skipper zelf bewaart.

Meer, in het Engels: [Berekende waarden](../../calculations.md) · [Scripts](../../scripts.md).
