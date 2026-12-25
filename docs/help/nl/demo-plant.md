# De demofabriek

Een kleine verzonnen zuivelfabriek om Skipper mee uit te proberen. Hij draait op twee gesimuleerde
PLC's, dus niets wat je daar doet komt bij een echte machine.

![Overzicht van de demofabriek](../../images/demo-overview.png)

## Wat zit erin

| Deel | Wat je ziet |
|---|---|
| Ontvangst | drie tanks met rauwe melk, `TA100100` tot en met `TA100300` |
| Pasteur | `WW150100`: verhitten tot 72,5 °C, een houderbuis en koelen |
| Opslag | drie tanks met gepasteuriseerde melk, `TA200100` tot en met `TA200300` |

Met kleppen, pompen, roerwerken, metingen, alarmen, trends en batches. De tanks vullen en legen vanzelf.
De twee PLC's rekenen elk voor zich: een klep dichtzetten in de ontvangst houdt de pasteur niet tegen.

## Openen

Open *Procesbeelden* (`/hmi`). Een nieuwe Skipper begint met het overzicht. Met het menu bovenaan ga je
naar de P&ID van elk deel, en van daar naar *Trends en alarmen*.

Zie je je eigen beelden? Open dan `/hmi?layout=Demo&d=Demo%20overview`.

![P&ID van de pasteur](../../images/demo-pasteuriser.png)

## Inloggen

Voor elke rol is er een account. Het wachtwoord is hetzelfde als de naam.

| Naam | Rol | Probeer dit |
|---|---|---|
| `kijker` | kijker | rondkijken; geen enkele knop werkt |
| `operator` | operator | kleppen en fases bedienen; het setpunt van `TIC150160` is een parameter, dus dat zie je alleen |
| `ontvangst` | Operator ontvangst (eigen rol) | de ontvangst bedienen en daar alarmen accepteren; de rest alleen bekijken |
| `onderhoud` | onderhoud | een storing resetten, de alarmen van een klep onderdrukken |
| `teamleider` | teamleider | dat setpunt wijzigen, of een wijzigingsset maken onder *Recepten* |
| `engineer` | engineer | alles |

> Iedereen kan deze wachtwoorden raden. Verwijder de accounts op *Gebruikers* (`/users`) voordat je een
> echte PLC aansluit. Is die er al, dan worden ze niet toegevoegd.

## Probeer dit eens

Log in als `teamleider` of `engineer`; als `operator` kun je alles behalve stap 2.

1. **Bedien een klep.** Open de P&ID van de ontvangst en klik op een klep, zoals `PV100101`. Zet
   hem op het tabblad *Bediening* eerst op **Hand** en stuur hem daarna open of dicht. Zet hem na afloop
   terug op **Automaat**.
2. **Maak een alarm.** Klik in de P&ID van de pasteur op de regelaar `TIC150160` en zet het setpunt op
   70 °C. Onder 71,5 °C gaat de melk terug naar de voorloopbak en komt er een alarm. Zet hem daarna
   terug op 72,5 °C.
3. **Pauzeer de pasteur.** Klik op het blok `WW150100` en kies **Hold**. Het gebied krijgt een gele rand
   in het menu. Met **Restart** gaat hij verder.
4. **Reset een storing.** Elke 15 minuten gaat er een klep, pomp of roerwerk in storing. Die verdwijnt na
   anderhalve minuut, of als je hem reset in de faceplate.
5. **Bekijk een batch.** De pasteur begint elke 15 minuten aan een batch. Open *Batches* (`/batches`) voor
   de stappen, trends en alarmen, ook als pdf.

![Batch van de pasteur](../../images/demo-batch.png)

Meer over deze schermen: [Procesbeelden en bedienen](displays.md) · [Alarmen](alarms.md) ·
[Batches](batches.md).

## Installeren

Dit doet wie de servers beheert, op de beheer-VM.

- **Nieuwe installatie:** de demofabriek komt vanzelf mee als er een VM met de rol `plc-sim` is en
  Skipper nog leeg is. Laat `plc-sim` weg om met een lege Skipper te beginnen.
- **Bestaande installatie:** [werk Skipper eerst bij](../../beheer-vm.md#6-onderhoud) en geef daarna:

  ```bash
  sudo skipper-fleet demo
  ```

  Alleen wat er nog niet is, komt erbij. Wat je zelf hebt gemaakt of aangepast, blijft zoals het is. De
  VM `plc-sim` is nodig, en de opdracht stopt zonder iets te doen als er wijzigingen klaarstaan die nog
  niet gedeployd zijn.

Meer: [Servers en updates](../../beheer-vm.md#3-inrichten) ·
[Hoe de demofabriek is gemaakt, en hem op één machine draaien](../../../deploy/examples/demo-plant/README.md)
(Engels).
