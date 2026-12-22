### Toegevoegd
- HTTPS in de runtime (`[api] tls = true`, rustls): eigen certificaat (`tls_cert`,
  `tls_key`, herladen bij vervanging zonder herstart) of een zelfgemaakt certificaat in
  `tls_dir` met de vingerafdruk in de log; `http_redirect` stuurt http door naar https.
  Beveiligingsheaders op elke pagina, HSTS met HTTPS.
