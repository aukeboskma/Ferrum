### Toegevoegd
- Centrale IO-lijst (`/io`): elk PLC-adres staat één keer in de lijst onder een tagnaam, en
  een attribuut koppel je met `@TAGNAAM`. Bewerken en plakken als in een spreadsheet,
  importeren uit STEP 7 (symbolentabel en AWL), CSV en Excel, en veel attributen in één keer
  koppelen op naam of adres. Je ziet welke IO nergens gebruikt wordt en welke attributen nog
  geen IO hebben. Zie `docs/io-list.md`.
- Koppeling op de template met `@{name}.Attribuut` geldt voor alle objecten van die template.
