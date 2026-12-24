### Beveiliging
- Het verkeer naar de databases en tussen de VM's is versleuteld, ook bij databases met een kopie
  (Patroni en etcd). `skipper-fleet` maakt de certificaten. Een bestaande opstelling gaat vanzelf
  over bij `skipper-fleet update`, zonder dat het lezen van de PLC's stopt.
- Het wachtwoord van de mailserver staat versleuteld in de configuratiedatabase. De sleutel staat op
  de servers (`[secrets] key_file`). Een wachtwoord dat er al leesbaar stond, wordt vanzelf versleuteld.
