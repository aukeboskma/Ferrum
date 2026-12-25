# Werkplekken en e-mail
<!-- screens: /stations /mail -->

## Bedien-pc's

De **Skipper-client** voor Windows toont Skipper schermvullend op alle monitoren van een pc. Op
*Werkplekken* (`/stations`) kies je wat elke monitor laat zien.

1. Zet `skipper-client.exe` in een vaste map, zoals `C:\Skipper\`, en start hem.
2. Kies de server die hij vindt, of typ het adres in.
3. Log in op één monitor. De pc staat daarna op de pagina *Werkplekken*.
4. Klik daar op een monitor en kies de indeling en wat hij toont: een beeld, de alarmen, een trend.

Na het opslaan volgt de pc binnen 15 seconden.

![De monitoren van een werkplek instellen](../../images/workstations.png)

**Geluid bij niet-geaccepteerde alarmen** stel je in per pc. Een nieuwe versie van de client deel je op
dezelfde pagina uit aan alle pc's.

## E-mail bij alarmen

Op *E-mail* (`/mail`) bepaal je wie welke mails krijgt.

1. Vul de mailserver in en klik op **Testmail sturen**.
2. Klik op **+ Nieuwe regel** en vul de adressen in.
3. Kies waarover: alarmen tot een prioriteit, [gebeurtenissen](events.md) die te lang duren, of meldingen
   van Skipper zelf, zoals een PLC die weg is.
4. Kies wanneer: altijd, of bijvoorbeeld alleen 's avonds en 's nachts.

Twee instellingen voorkomen te veel mail: *alleen als het zo lang duurt*, en *alleen als niemand het heeft
geaccepteerd*.

Bij **Verstuurde mails** op de pagina zie je wat er is verstuurd en wat de mailserver niet aannam.

> Ligt het netwerk of Skipper zelf eruit, dan komt er ook geen mail. Gebruik mail niet als enige
> beveiliging voor mensen of product.

Meer, in het Engels: [Werkplekken](../../workstations.md) · [E-mail](../../mail.md).
