### Opgelost
- Na een herstart van PostgreSQL maakt de runtime weer verbinding met de configuratiedatabase.
  Eerder merkte hij nieuwe deployments pas op na een herstart van de runtime zelf.
- Fencing bij redundantie werkt ook als de configuratiedatabase niet meer antwoordt zonder
  de verbinding te verbreken (netwerk weg): de lease-aanroep heeft een korte maximale
  wachttijd, de controle valt op 4/5 van de leasetijd en de schermen hebben een eigen
  verbinding, zodat een lange engineeringactie de lease niet ophoudt.
