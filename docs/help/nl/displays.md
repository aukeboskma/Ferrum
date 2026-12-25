# Procesbeelden en bedienen
<!-- screens: /hmi /#objects /#live /station -->

*Procesbeelden* (`/hmi`) laat de fabriek zien als tekening met actuele waarden.

![Procesbeeld met een faceplate](../../images/process-display.png)

## Rondkijken

- Kies een beeld in de lijst links of in het menu van jullie fabriek.
- Een beeld is normaal helemaal zichtbaar en staat vast. Bij sommige beelden heeft de engineer
  scrollen en zoomen aangezet. Daar zoom je met het scrollwiel of de knoppen **−**, **Passend**
  en **+**, en sleep je aan de achtergrond om het beeld te verschuiven.
- Bij **Lagen** zet je delen van de tekening aan en uit, zoals de tagnamen.
- **Tags** (Alt+T) toont de naam van elk object en elke tag. Klik op een naam om hem te kopiëren.

## Een klep, motor of unit bedienen

1. Klik op het symbool. De *faceplate* gaat open: een venster met waarden, knoppen, alarmen en een
   trend.
2. Klik op het commando dat je nodig hebt, zoals open of dicht.
3. Bevestig als Skipper daarom vraagt.

![Tabblad om een klep te bedienen](../../images/operate-valve.png)

Klik je met de rechtermuisknop op een symbool, dan krijg je een menu met de commando's.

Sommige commando's vragen meer dan één klik:

| Skipper vraagt om | Wanneer |
|---|---|
| niets | gewone commando's |
| een bevestiging | commando's die je niet per ongeluk wilt geven |
| je eigen wachtwoord | kritieke commando's |
| je wachtwoord en een tweede persoon | zeer kritieke commando's. De tweede persoon heeft hetzelfde recht nodig |

Elk commando wordt vastgelegd met je naam, de oude en de nieuwe waarde. Ook als het is geweigerd.

## Een knop is grijs of weigert

| Wat er staat | Wat het betekent |
|---|---|
| Bedienen werkt alleen in een simulatie-omgeving | Het commando is niet vrijgegeven voor de echte PLC. Vraag een engineer |
| Je hebt hier geen recht voor | Vraag een engineer om het recht |
| Voorwaarden niet in orde | Een interlock in de PLC houdt de start tegen. De faceplate laat zien welke voorwaarde |
| De toestand is intussen veranderd | Iemand anders of de PLC was sneller. Kijk opnieuw en herhaal het als dat nodig is |

Interlocks zitten in de PLC. Skipper laat ze zien en kan er niet omheen.

## Als je een waarde niet kunt vertrouwen

Een waarde die niet goed is, is herkenbaar gemarkeerd. Meestal is de verbinding met de PLC weg. De
laatst bekende waarde blijft staan, maar is oud. Zie [Als er iets niet klopt](troubleshooting.md).

## Objecten en live tags

- *Objecten* (`/#objects`) toont de fabriek als boom. Rechts staan de waarden, alarmen en onderdelen
  van het object dat je kiest. Handig als iets niet op een beeld staat.
- *Live tags* (`/#live`), in de werkruimte *Ontwikkelen*, is de lijst van alle tags met hun waarde en
  kwaliteit.

## Een bedien-pc met meer monitoren

Daar vind je de hulp, de screenshots en **Deze monitor herladen** onder de knop ☰ rechtsboven. Een
engineer stelt in wat elke monitor toont, zie [Werkplekken en e-mail](workstations-and-mail.md).
