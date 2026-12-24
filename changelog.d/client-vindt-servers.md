### Toegevoegd
- De Windows-client zoekt zelf de Skipper-servers op het netwerk en toont ze in zijn instellingen.
  Hij stelt één vraag (mDNS) en loopt geen adressen of poorten af, zodat oude PLC's er geen last
  van hebben. Voor een server in een ander VLAN vul je het adres nog zelf in. Uit te zetten met
  `[api] discovery = false`.
