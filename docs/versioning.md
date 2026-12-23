# Versiebeheer in Skipper

Skipper gebruikt [Semantic Versioning 2.0](https://semver.org/lang/nl/) op twee niveaus.

## 1. De software

Alle crates in de workspace delen één versie (`[workspace.package] version` in `Cargo.toml`).

| Deel    | Ophogen bij                                                               |
|---------|---------------------------------------------------------------------------|
| MAJOR   | Incompatibele wijziging: API, databaseschema zonder migratie, configformaat |
| MINOR   | Nieuwe functionaliteit die bestaande installaties niet breekt             |
| PATCH   | Bugfix zonder gedragswijziging voor de gebruiker                          |

Zolang de versie `0.x` is, mag een MINOR-stap nog breken (dat zegt SemVer ook).
Elke release krijgt een git-tag `vX.Y.Z` en een sectie in `CHANGELOG.md`.
Tot die tijd staan de wijzigingen per pull request in `changelog.d/`;
`scripts/changelog.py release X.Y.Z` voegt ze samen.

## 2. Engineeringobjecten

Elk object (template, instantie, script, scangroep) krijgt een eigen SemVer-versie.
Bij elke deploy berekent Skipper de volgende versie uit het soort wijziging
(`skipper_core::version::bump`):

| Wijziging                                                     | Stap  |
|---------------------------------------------------------------|-------|
| Attribuut verwijderd of hernoemd, datatype gewijzigd          | MAJOR |
| Attribuut, alarm of script toegevoegd                         | MINOR |
| Omschrijving, grenzen, schaling, scan-interval aangepast      | PATCH |

De runtime meldt per object welke versie draait. De auditlog bewaart per deploy
wie, wanneer, van welke naar welke versie, en de volledige diff. Zo is altijd na
te gaan welke versie van een object op een bepaald moment actief was.
De uitwerking volgt in fase 2 (objectmodel en deploy).
