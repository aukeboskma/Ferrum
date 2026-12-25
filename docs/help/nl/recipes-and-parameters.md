# Recepten en parameters
<!-- screens: /recipes /parameters /parameter-sets -->

| Pagina | Waarvoor |
|---|---|
| *Recepten* (`/recipes`) | de instellingen per product, met goedkeuring |
| *Parameters* (`/parameters`) | de instellingen van de fabriek in de PLC: elke dag een back-up, en wat er veranderde |
| *Wijzigingssets* (`/parameter-sets`) | meer parameters in één keer wijzigen |

## Een recept wijzigen

![Een recept dat afwijkt van de PLC](../../images/recipes.png)

1. Kies het recept en klik op **Nieuwe versie**. Je krijgt een concept; de goedgekeurde versie blijft
   zoals hij is.
2. Wijzig de waarden. Elke waarde moet binnen zijn grenzen blijven.
3. Klik op **Ter goedkeuring aanbieden**.
4. Iemand anders opent het en klikt op **Goedkeuren**, met zijn eigen wachtwoord. Wie eraan heeft
   gewerkt, kan het niet goedkeuren, tenzij een engineer die regel heeft uitgezet.

In de lijst zie je bij elk goedgekeurd recept of de PLC dezelfde waarden heeft. Met **Vergelijk met**
zet je de PLC of een andere versie ernaast.

> **Naar PLC** werkt alleen in een simulatie. Voor de echte fabriek moeten de waarden nog op de
> gebruikelijke manier in de PLC komen.

## Wat is er in de PLC gewijzigd?

*Parameters* leest de instellingen elke dag en bewaart ze. Bij **Verschillen** zie je elke waarde die
anders is dan in de vorige back-up, en of dat via Skipper ging of daarbuiten, bijvoorbeeld met STEP 7.

Skipper zet een back-up nooit zelf terug in de PLC.

## Meer parameters wijzigen

1. Open *Wijzigingssets*, kies de parameters en vul de nieuwe waarden en een reden in.
2. **Voorbeeld maken** leest de huidige waarden. Er wordt nog niets geschreven.
3. Controleer de lijst en klik op **Deze set uitvoeren**.

Skipper schrijft ze een voor een en leest elke waarde terug. Bij het eerste probleem stopt hij. Wat al
was geschreven, blijft gewijzigd. Lees dus het resultaat.

Meer, in het Engels: [Recepten](../../recipes.md) · [Parameters](../../parameters.md) ·
[Wijzigingssets](../../parameter-sets.md).
