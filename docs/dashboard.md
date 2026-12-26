# Dashboard van servers en engines

`/dashboard` laat in één oogopslag zien wat er draait en of het gezond is. De pagina ververst
elke 5 seconden en gebruikt dezelfde gegevens als de pagina *Systeem*
([systeembewaking.md](systeembewaking.md)): de meldingen van de agents en runtimes in de
database `skipper_monitor`. Zonder `[monitor]` in `runtime.toml` blijft de pagina leeg.

![Dashboard](images/dashboard.png)

## Servers

Een tegel per VM met CPU, geheugen, de volste schijf, hoeveel services draaien en of er een
engine op staat. Bij een database staat er ook hoeveel verbindingen in gebruik en nog vrij zijn;
de balk wordt oranje vanaf 80 % en rood vanaf 95 %. De kleur is de slechtste toestand van de VM en zijn engine. Grijs: de agent
meldt al drie rondes niets. Klik op een tegel voor de details op *Systeem*.

## Engines

In System Platform draait een server engines, een engine heeft scangroepen en een scangroep
heeft objecten. In Skipper is dat:

| System Platform | Skipper                                                                |
|-----------------|------------------------------------------------------------------------|
| Platform        | VM met een agent                                                       |
| AppEngine       | Een serverpaar (`[redundancy] group`, bijv. `pair1`) of het scriptpaar |
| DI-object       | Een PLC in de toewijzing van het paar                                  |
| Scangroep       | Een scangroep van die PLC (`default`, `fast`, …)                       |
| Object          | De objecten met tags in die scangroep                                  |

Skipper draait één engine per VM: de runtime op die VM leest alle PLC's die aan zijn paar zijn
toegewezen. Meer engines op één server zijn niet nodig om de PLC's te verdelen; daarvoor maak
je meer paren.

Per engine zie je de leden met hun rol (actief, reserve, meldt niet), de laatste omschakeling
met de oorzaak, en per PLC de scangroepen: gevraagd en werkelijk interval, hoe lang een ronde
duurt, wanneer er voor het laatst goed is gelezen, het aantal tags en de objecten. Een
werkelijk interval dat 1,5 keer te lang is wordt oranje; langer dan 30 s niet goed gelezen
wordt rood. Bij een scriptpaar staan de scripts met hun fouten.

De indeling (welke objecten in welke scangroep) meldt de runtime bij het starten, na elke
nieuwe toewijzing en elke 10 minuten; de tijden elke 5 seconden.

## Gedwongen omschakeling

Een engineer ziet bij een paar met een actieve server en een reserve de knop *Omschakelen naar
…*. Klik twee keer (de tweede klik binnen 8 seconden) om te bevestigen. Dan:

1. Skipper controleert dat er precies één actieve server en één reserve vers melden; anders
   weigert hij (geen actieve server, geen reserve, geen paar, of er loopt al een opdracht).
2. De opdracht komt in `mon_command` en in het audit trail (`forced_switch`).
3. De actieve server pakt hem binnen 2 seconden op, controleert opnieuw, meldt
   `forced_switch` met wie erom vroeg, en stopt netjes: hij geeft de lease vrij.
4. De reserve neemt direct over (gemeten op één machine: 0,3 s). systemd start de gestopte
   runtime opnieuw en die komt terug als reserve.

Een opdracht die na 30 seconden niet is opgepakt vervalt. Een gedwongen omschakeling geeft
geen systeemalarm: dat komt alleen bij een omschakeling omdat de actieve server wegviel.

## In processchermen

In de schermeditor staan bij de alarmelementen twee nieuwe: **Servers** (optioneel één VM)
en **Engines** (optioneel één paar, het veld *Engine*). Ze tonen hetzelfde als de pagina, ook
de knop voor een engineer. In de editor zie je een voorbeeld.

## API

| Route                              | Rol      | Wat                                              |
|------------------------------------|----------|--------------------------------------------------|
| `GET /api/system/engines`          | viewer   | VM's, engines, indeling, omschakelingen, opdrachten |
| `POST /api/system/engines/switch`  | engineer | `{"group":"pair1"}`; 409 met de reden bij weigeren |
