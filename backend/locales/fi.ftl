# Suomenkielinen tekstiluettelo. Avaimet ja viitekommentit ovat en.ftl:ssä; puuttuva avain
# palaa englantiin. Ks. docs/TRANSLATING.md.
# Aluksi vain raportti: otsikot, seuraukset, oireet ja korjausten nimet.

## asetukset

settings-language-name = suomi

## USB-terveyskortti

usb-health-ready = Valmis soitettavaksi
usb-health-needs-repair = Tämä USB pitää korjata
usb-health-needs-attention = Vaatii huomiotasi
usb-health-consequence-library = Osa soittimista näyttää eri kirjaston kuin toiset.
usb-health-consequence-damage = Soittimet voivat jumittua tai menettää soittolistoja, kunnes tämä korjataan.
usb-health-repair-backup = Varmuuskopio tehdään ensin.
usb-health-unchecked = Ääni- ja aaltomuototiedostoja ei ole tarkistettu, koska se on hidasta.
usb-health-unchecked-repair = Repair USB tarkistaa ja korjaa ne silti. Check files etsii:
usb-health-unchecked-ready = Check files etsii:
usb-health-unchecked-audio = puuttuvia, siirrettyjä tai kahdesti kopioituja äänitiedostoja ja tiedostoja, jotka eivät näy soittimilla
usb-health-unchecked-waveforms = vääränlaisia tai tyhjiä aaltomuotoja
usb-health-unchecked-bpm = BPM- tai key-arvoja, jotka eivät vastaa tahtiruudukkoa
usb-health-engine-behind = Engine DJ -kirjasto on jäljessä; seuraava vienti päivittää sen.
usb-attention-no-database = Tällä USB-tikulla ei ole soitintietokantaa. Vie kirjasto tikulle ensin.
usb-repaired-line = Korjattu: { $line }
usb-repair-failed-line = Ei korjattu: { $line }
usb-repaired-missing-audio-removed = { $count ->
    [one] Poistettu tietokannoista { $count } kappale, jonka äänitiedosto puuttuu.
   *[other] Poistettu tietokannoista { $count } kappaletta, joiden äänitiedosto puuttuu.
}
usb-repaired-duplicates-deleted = { $count ->
    [one] Poistettu USB-tikulta { $count } ylimääräinen äänitiedosto.
   *[other] Poistettu USB-tikulta { $count } ylimääräistä äänitiedostoa.
}
usb-repair-name-needed = { $count ->
    [one] Tällä USB-tikulla on { $count } äänitiedosto, jota mikään soitin ei listaa. Repair USB lisää sen uuteen soittolistaan, jotta se löytyy ja soi. Nimeä soittolista tai pidä ehdotettu nimi.
   *[other] Tällä USB-tikulla on { $count } äänitiedostoa, joita mikään soitin ei listaa. Repair USB lisää ne uuteen soittolistaan, jotta ne löytyvät ja soivat. Nimeä soittolista tai pidä ehdotettu nimi.
}

## oireet: mitä soittimella huomaa

usb-symptom-damage = USB-tikulla on vaurioita, jotka voivat jumittaa soittimet tai kadottaa soittolistoja.
usb-symptom-database-missing = Osa soittimista ei näytä mitään musiikkia: toinen soitintietokannoista puuttuu.
usb-symptom-playlists-missing = { $count ->
    [one] { $count } soittolista puuttuu osalta soittimista.
   *[other] { $count } soittolistaa puuttuu osalta soittimista.
}
usb-symptom-folders-missing = { $count ->
    [one] { $count } soittolistakansio puuttuu osalta soittimista.
   *[other] { $count } soittolistakansiota puuttuu osalta soittimista.
}
usb-symptom-playlist-tracks = { $count ->
    [one] Soittolistassa { $count } on eri kappaleet soittimesta riippuen.
   *[other] Soittolistassa { $count } on eri kappaleet soittimesta riippuen.
}
usb-symptom-playlist-order = { $count ->
    [one] { $count } soittolista soi eri järjestyksessä soittimesta riippuen.
   *[other] { $count } soittolista soi eri järjestyksessä soittimesta riippuen.
}
usb-symptom-playlist-position = { $count ->
    [one] { $count } soittolista on eri kohdassa listaa soittimesta riippuen.
   *[other] { $count } soittolista on eri kohdassa listaa soittimesta riippuen.
}
usb-symptom-duplicate-entries = { $count ->
    [one] Soittolista { $count } näyttää kappaleen tai soittolistan kahdesti osalla soittimista.
   *[other] Soittolista { $count } näyttää kappaleen tai soittolistan kahdesti osalla soittimista.
}
usb-symptom-tracks-missing = { $count ->
    [one] { $count } kappale puuttuu osalta soittimista.
   *[other] { $count } kappaletta puuttuu osalta soittimista.
}
usb-symptom-track-count = Osa soittimista näyttää väärän kappalemäärän.
usb-symptom-history = { $count ->
    [one] { $count } soittohistoriaistunto puuttuu osalta soittimista.
   *[other] { $count } soittohistoriaistuntoa puuttuu osalta soittimista.
}
usb-symptom-track-details = { $count ->
    [one] { $count } kappale näyttää eri tiedot (artisti, albumi, kansikuva…) soittimesta riippuen.
   *[other] { $count } kappale näyttää eri tiedot (artisti, albumi, kansikuva…) soittimesta riippuen.
}
usb-symptom-bpm-key = { $count ->
    [one] { $count } kappale näyttää eri BPM- tai key-arvon soittimesta riippuen.
   *[other] { $count } kappale näyttää eri BPM- tai key-arvon soittimesta riippuen.
}
usb-symptom-missing-text = { $count ->
    [one] { $count } kappale näyttää säröytyneen tai puuttuvan tekstin osalla soittimista.
   *[other] { $count } kappale näyttää säröytyneen tai puuttuvan tekstin osalla soittimista.
}
usb-symptom-missing-audio = { $count ->
    [one] { $count } kappaletta ei voi soittaa: sen äänitiedosto puuttuu.
   *[other] { $count } kappaletta ei voi soittaa: niiden äänitiedosto puuttuu.
}
usb-symptom-moved-audio = { $count ->
    [one] { $count } kappaletta ei voi soittaa: sen äänitiedosto on siirretty tai nimetty uudelleen.
   *[other] { $count } kappaletta ei voi soittaa: niiden äänitiedosto on siirretty tai nimetty uudelleen.
}
usb-symptom-duplicate-audio = { $count ->
    [one] { $count } äänitiedosto on tikulla kahdesti.
   *[other] { $count } äänitiedostoa on tikulla kahdesti.
}
usb-symptom-unlisted-audio = { $count ->
    [one] { $count } äänitiedosto tikulla ei näy soittimilla.
   *[other] { $count } äänitiedostoa tikulla ei näy soittimilla.
}
usb-symptom-empty-analysis = { $count ->
    [one] { $count } kappaleelta puuttuu aaltomuoto tai tahtiruudukko.
   *[other] { $count } kappaleelta puuttuu aaltomuoto tai tahtiruudukko.
}
usb-symptom-wrong-analysis = { $count ->
    [one] { $count } kappale näyttää väärän aaltomuodon tai tahtiruudukon.
   *[other] { $count } kappale näyttää väärän aaltomuodon tai tahtiruudukon.
}
usb-symptom-irregular = Osa soitintietokannoista on epäsäännöllisiä; työpöytä-DJ-ohjelmat voivat valittaa.

## korjausten nimet

repair-fix-empty-analysis = Korjaa tyhjät analyysitiedostot
repair-fix-bpm-key = Korjaa BPM/key-ristiriita
repair-fix-app-analysis = Päivitä analyysitiedostot tästä sovelluksesta
repair-fix-flac-seek = Lisää puuttuva FLAC-hakuhakemisto
repair-fix-ec-conflict = Korjaa taulun kirjoitusosoittimen ristiriita
repair-fix-truncated = Korjaa katkaistu tauluketju
repair-fix-torn-growth = Korjaa repeytyneet kasvusivut (keskeytynyt vienti)
repair-fix-t19 = Aktivoi PDB-historia-sivu
repair-fix-string-alignment = Korjaa merkkijonojen kohdistus
repair-fix-artist-layout = Korjaa artistinimen asettelu
repair-fix-header = Korjaa PDB-otsakkeen yhteensopivuuskenttä
repair-fix-duplicate-copies = Poista ylimääräiset äänitiedostokopiot
repair-fix-unindexed = Lisää listaamattomat äänitiedostot soittolistalle
repair-fix-unindexed-default-name = Listaamattomat
repair-fix-relink = Yhdistä siirretyt äänitiedostot uudelleen
repair-fix-missing-audio = Poista viittaukset puuttuviin äänitiedostoihin
repair-fix-history-sync = Synkronoi soittohistoria tietokantojen välillä
repair-fix-strict-parity = Päivitä vientitietokannat tiukkaan vastaavuuteen
repair-fix-strict-parity-pdb-missing = Tässä USB-tikussa on eDB mutta ei PDB:tä, joten vanhemmat soittimet eivät näytä musiikkia. Luo PDB:n kuten Initialize USB ja kirjoittaa jokaisen eDB-soittolistan siihen.
repair-fix-strict-parity-edb-missing = Tässä USB-tikussa on PDB mutta ei eDB:tä, joten uudemmat soittimet ja rekordbox eivät näytä musiikkia. Luo eDB:n kuten Initialize USB ja kirjoittaa jokaisen PDB-soittolistan siihen.
repair-fix-empty-duplicate-playlists = Poista tyhjät kaksoissoittolistat
repair-fix-stale-btree = Korjaa vanhentunut sentinel-B-puu-indeksi
repair-fix-footer-transaction = Korjaa PDB-sivujen alatunnisteet
repair-fix-page-headers = Korjaa vaurioituneet PDB-sivuotsakkeet
repair-fix-damaged-tracks = Yhdistä vaurioituneet kappalerivit
repair-fix-rebuild-damaged-tracks = Rakenna vaurioituneet kappalerivit uudelleen
repair-fix-damaged-playlists = Korjaa vaurioituneet soittolistat

## mitä tiukka vastaavuus muutti

repair-strict-parity-summary = yhdistetty { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
}; eDB: { $edbadded ->
    [one] { $edbadded } rivi
   *[other] { $edbadded } riviä
} lisätty, { $edbchanged } muutettu; PDB: { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
} lisätty, { $trackschanged } muutettu, { $pdbplaylists ->
    [one] { $pdbplaylists } soittolista
   *[other] { $pdbplaylists } soittolistaa
} lisätty, { $duplicates ->
    [one] { $duplicates } kaksoiskirjaus
   *[other] { $duplicates } kaksoiskirjausta
} poistettu
repair-strict-parity-played-tracks = kopioitu { $count ->
    [one] { $count } soitettu kappale
   *[other] { $count } soitettua kappaletta
} tietokantaan, josta ne puuttuivat; { $summary }
repair-strict-parity-history-synced = kopioitu { $count ->
    [one] { $count } soittohistoriaistunto
   *[other] { $count } soittohistoriaistuntoa
}; { $summary }
repair-strict-parity-rebuilt-pdb = puuttuva PDB rakennettu eDB:stä; { $summary }
repair-strict-parity-rebuilt-edb = puuttuva eDB rakennettu PDB:stä; { $summary }
repair-strict-parity-flattened-copies = poistettu { $count ->
    [one] { $count } kansiossa olevan soittolistan ylimääräinen eDB-kopio
   *[other] { $count } kansiossa olevien soittolistojen ylimääräistä eDB-kopiota
}; { $summary }
repair-strict-parity-folders-added = lisätty { $count ->
    [one] { $count } tyhjä kansio
   *[other] { $count } tyhjää kansiota
}, jotka vain toisessa tietokannassa oli; { $summary }
repair-strict-parity-same-name-merged = yhdistetty samannimiset soittolistat samassa kansiossa ({ $count ->
    [one] { $count } soittolista poistettu
   *[other] { $count } soittolistaa poistettu
}); { $summary }

## luvut

format-decimal-separator = ,

## diagnostiikka: tarkistusten nimet

diagnostics-action-engine-write = Kirjoita Engine DJ -kirjasto nyt
diagnostics-area-playlists = Soittolistat
diagnostics-area-track-details = Kappaleen tiedot
diagnostics-check-artist-layout = Esittäjänimen asettelu
diagnostics-check-artist-layout-moved = { $count ->
    [one] { $count } esittäjän rivi
   *[other] { $count } esittäjän riviä
  }
diagnostics-check-artist-layout-ok = Kaikki esittäjänimet ovat siellä, minne rekordbox ne laittaa
diagnostics-check-bpm-key = BPM:n ja sävellajin yhtäpitävyys
diagnostics-check-bpm-key-mismatch = { $count ->
    [one] { $count } äänitiedosto
   *[other] { $count } äänitiedostoa
  }
diagnostics-check-bpm-key-ok = PDB ja eDB ovat samaa mieltä BPM:stä ja sävellajista jokaisella kappaleella
diagnostics-check-cross-check = Ristitarkistus
diagnostics-check-cross-check-detail = t00-kappaleet { $tracks }, t08-tietueet { $entries }
diagnostics-check-drive-layout = Osiointi
diagnostics-check-drive-layout-ok = Yksi MBR-osio, jonka tiedostojärjestelmä on { $fs }, kuten soittimet odottavat
diagnostics-check-drive-layout-reformat = Jotta jokainen soitin varmasti lukee tämän, varmuuskopioi USB, alusta se yhdellä MBR-osiolla ja FAT32:lla (ohjeet sovelluksen dokumentaation kohdassa USB-muistitikun valmistelu) ja kopioi kaikki takaisin.
diagnostics-check-edb = eDB
diagnostics-check-edb-analysis = eDB:n analyysiviittaukset
diagnostics-check-edb-analysis-detail = { $with }/{ $total } soittolistaan liitettyä sisältöriviä, joilla on analyysipolku; { $refs ->
    [one] { $refs } yksilöllinen nippuviittaus
   *[other] { $refs } yksilöllistä nippuviittausta
  } { $entries ->
    [one] { $entries } soittolistamerkintä
   *[other] { $entries } soittolistamerkintää
  }
diagnostics-check-edb-analysis-no-data = eDB:n soittolistatietoja ei ole saatavilla
diagnostics-check-edb-analysis-no-tracks = eDB:ssä ei ole kappaleita
diagnostics-check-edb-history = eDB:n historia
diagnostics-check-edb-history-counts = { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
  } { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
  }
diagnostics-check-edb-missing = Tiedostoa ei löytynyt
diagnostics-check-edb-opened = Avattiin onnistuneesti
diagnostics-check-edb-paths = eDB:n indeksoidut polut
diagnostics-check-edb-unable = Ei voi avata
diagnostics-check-empty-duplicate-playlists = Tyhjät kaksoissoittolistat
diagnostics-check-empty-duplicate-playlists-detail = { $count ->
    [0] millään tyhjällä soittolistalla ei ole samannimistä soittolistaa, jossa on kappaleita
    [one] { $count } tyhjällä soittolistalla on samanniminen soittolista, jossa on kappaleita; Repair USB poistaa sen
   *[other] { $count } tyhjällä soittolistalla on samanniminen soittolista, jossa on kappaleita; Repair USB poistaa ne
  }
diagnostics-check-engine-missing = Ei tällä USB:llä
diagnostics-check-engine-sync = Vastaa PDB:tä
diagnostics-check-engine-upkeep = Pidetty ajan tasalla
diagnostics-check-history-empty = tyhjä
diagnostics-check-history-page = PDB:n historia-sivu
diagnostics-check-history-page-mismatch = t19 ei vastaa kappalemäärää eikä eDB:n ominaisuusariviä — vanhemmat soittimet voivat näyttää 0 tai 1 kappaletta. Korjaus hoitaa tämän.
diagnostics-check-history-pointers = Historiaosoittimet
diagnostics-check-no = ei
diagnostics-check-no-pdb-data = PDB-tietoja ei ole saatavilla
diagnostics-check-nrs-wrapping = nrs-kääntö
diagnostics-check-nrs-wrapping-detail = { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
diagnostics-check-num-rl-pages = num_rl=8191-sivut
diagnostics-check-num-rl-pages-detail = { $count } / { $total ->
    [one] { $total } sivu
   *[other] { $total } sivua
  }
diagnostics-check-orphaned-entries = Orvot merkinnät
diagnostics-check-orphaned-entries-detail = { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
  } { $tracks ->
    [one] { $tracks } kappale-ID
   *[other] { $tracks } kappale-ID:tä
  }
diagnostics-check-overall-resolution = Kokonaisratkeavuus
diagnostics-check-overall-resolution-detail = { $resolved }/{ $total } merkintää ratkeaa ({ NUMBER($percent) } %) { $playlists ->
    [one] { $playlists } soittolistalla
   *[other] { $playlists } soittolistalla
  }
diagnostics-check-parity-artwork = Kansikuvien yhtäpitävyys
diagnostics-check-parity-artwork-detail = { $count ->
    [one] { $count } soittolistaan liitetty kappale
   *[other] { $count } soittolistaan liitettyä kappaletta
  }
diagnostics-check-parity-dictionary = PDB:n sanakirja-ID:iden ratkeaminen
diagnostics-check-parity-dictionary-detail = { $count ->
    [one] { $count } soittolistaan liitetty kappale
   *[other] { $count } soittolistaan liitettyä kappaletta
  }
diagnostics-check-parity-duplicates = PDB:n kaksoismerkinnät
diagnostics-check-parity-duplicates-detail = { $count ->
    [one] { $count } kaksois-PDB-soittolistamerkintä
   *[other] { $count } kaksois-PDB-soittolistamerkintää
  }
diagnostics-check-parity-edb-metadata = eDB:n lähdetietojen täydellisyys
diagnostics-check-parity-edb-metadata-detail = { $count ->
    [one] { $count } soittolistaan liitetty eDB-kappale
   *[other] { $count } soittolistaan liitettyä eDB-kappaletta
  }
diagnostics-check-parity-folders = Soittolistakansioiden yhtäpitävyys
diagnostics-check-parity-folders-detail = { $count ->
    [0] mikään tyhjä kansio ei ole vain PDB:ssä tai vain eDB:ssä
    [one] { $count } tyhjä kansio vain PDB:ssä tai vain eDB:ssä
   *[other] { $count } tyhjää kansiota vain PDB:ssä tai vain eDB:ssä
  }
diagnostics-check-parity-identity = Soittolistojen identiteettien yhtäpitävyys
diagnostics-check-parity-identity-detail = { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
  }
diagnostics-check-parity-membership = Soittolistojen jäsenyyden yhtäpitävyys
diagnostics-check-parity-membership-detail = jäsenyyserot: vain PDB:ssä={ $pdb }, vain eDB:ssä={ $edb }
diagnostics-check-parity-ordering = Soittolistojen järjestyksen yhtäpitävyys
diagnostics-check-parity-ordering-detail = merkintäjärjestyksen erot={ $entries }, soittolistan lajittelujärjestyksen erot={ $playlists }
diagnostics-check-parity-paths = Mediasisällön ja analyysipolkujen yhtäpitävyys
diagnostics-check-parity-paths-detail = { $count ->
    [one] { $count } soittolistaan liitetty kappale
   *[other] { $count } soittolistaan liitettyä kappaletta
  }
diagnostics-check-parity-pdb-metadata = PDB:n metatietojen täydellisyys
diagnostics-check-parity-pdb-metadata-detail = { $count ->
    [one] { $count } soittolistaan liitetty PDB-kappale
   *[other] { $count } soittolistaan liitettyä PDB-kappaletta
  }
diagnostics-check-parity-rating-colour = Arvosanan ja värin yhtäpitävyys
diagnostics-check-parity-rating-colour-detail = { $count ->
    [one] { $count } soittolistaan liitetty kappale
   *[other] { $count } soittolistaan liitettyä kappaletta
  }
diagnostics-check-parse-warnings = Jäsennysvaroitukset
diagnostics-check-parse-warnings-detail = { $count ->
    [one] { $count } varoitus
   *[other] { $count } varoitusta
  }
diagnostics-check-path-agreement = PDB:n ja eDB:n polkujen yhtäpitävyys
diagnostics-check-path-agreement-agree = PDB:n ja eDB:n kanoniset polkujoukot täsmäävät
diagnostics-check-path-agreement-edb-only = { $count ->
    [one] { $count } vain eDB:ssä oleva polku
   *[other] { $count } vain eDB:ssä olevaa polkua
  }
diagnostics-check-path-agreement-pdb-only = { $count ->
    [one] { $count } vain PDB:ssä oleva polku
   *[other] { $count } vain PDB:ssä olevaa polkua
  }
diagnostics-check-path-agreement-played-tracks = { $count ->
    [one] { $count } niistä soitettu kappale, jonka "{ repair-fix-history-sync }" kopioi
   *[other] { $count } niistä soitettuja kappaleita, jotka "{ repair-fix-history-sync }" kopioi
  }
diagnostics-check-paths-count = { $count ->
    [one] { $count } kanoninen kappalepolku
   *[other] { $count } kanonista kappalepolkua
  }
diagnostics-check-pdb-analysis = PDB:n analyysiviittaukset
diagnostics-check-pdb-analysis-detail = { $with }/{ $total } kappaleriviä, joilla on analyysipolku; { $refs ->
    [one] { $refs } yksilöllinen nippuviittaus
   *[other] { $refs } yksilöllistä nippuviittausta
  }
diagnostics-check-pdb-exists = PDB on olemassa
diagnostics-check-pdb-exists-found = Löytyi
diagnostics-check-pdb-header = PDB:n otsakkeen yhteensopivuus
diagnostics-check-pdb-header-unknown = arvo { $value } tavuissa 0x10..0x14; odotettiin tunnettua yhteensopivaa arvoa
diagnostics-check-pdb-header-value = arvo { $value } tavuissa 0x10..0x14
diagnostics-check-pdb-history = PDB:n historia
diagnostics-check-pdb-history-counts = { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
  } { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
  } { $rows ->
    [one] { $rows } rivi
   *[other] { $rows } riviä
  }
diagnostics-check-pdb-page-headers = PDB:n sivujen otsakkeet
diagnostics-check-pdb-page-headers-damaged = { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
diagnostics-check-pdb-page-headers-footer = { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
diagnostics-check-pdb-page-headers-valid = u5, page_flags ja tranrf ovat kelvollisia kaikilla datasivuilla
diagnostics-check-pdb-parseable = PDB jäsentyy
diagnostics-check-pdb-parseable-counts = { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
  } { $artists ->
    [one] { $artists } esittäjä
   *[other] { $artists } esittäjää
  } { $albums ->
    [one] { $albums } albumi
   *[other] { $albums } albumia
  } { $genres ->
    [one] { $genres } genre
   *[other] { $genres } genreä
  } { $labels ->
    [one] { $labels } levymerkki
   *[other] { $labels } levymerkkiä
  } { $keys ->
    [one] { $keys } sävellaji
   *[other] { $keys } sävellajia
  } { $artworks ->
    [one] { $artworks } kansikuva
   *[other] { $artworks } kansikuvaa
  }
diagnostics-check-pdb-parseable-error = Jäsennysvirhe: { $error }
diagnostics-check-pdb-paths = PDB:n indeksoidut polut
diagnostics-check-pdb-playlists = PDB:n soittolistat
diagnostics-check-pdb-playlists-counts = { $nodes ->
    [one] { $nodes } puusolmu
   *[other] { $nodes } puusolmua
  } { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
  }
diagnostics-check-pdb-structure = PDB:n rakenteellinen eheys
diagnostics-check-pdb-structure-ec-conflict = { $count ->
    [one] { $count } taulu
   *[other] { $count } taulua
  }
diagnostics-check-pdb-structure-fails = { $parts } — Repair USB korjaa tämän
diagnostics-check-pdb-structure-ok = sentinel-b-puu, sivujen muodot, rivien ID:t ja kirjoitusosoittimet kunnossa
diagnostics-check-pdb-structure-ok-bookkeeping = sentinel-b-puu, sivujen muodot, rivien ID:t ja kirjoitusosoittimet kunnossa; rekordboxin transaktiokirjanpito: { $parts }
diagnostics-check-pdb-structure-stale-btree = { $count ->
    [one] { $count } sentinel
   *[other] { $count } sentineliä
  }
diagnostics-check-pdb-structure-torn-pages = { $count ->
    [one] { $count } empty_candidate-sivu
   *[other] { $count } empty_candidate-sivua
  }
diagnostics-check-pdb-structure-torn-tail = PDB:n häntä repeytyi keskeytyneessä viennissä
diagnostics-check-pdb-structure-truncated = { $count ->
    [one] { $count } taulu
   *[other] { $count } taulua
  }
diagnostics-check-playlist-data = Soittolistatiedot
diagnostics-check-predicted-counter = Ennakoitu soitinlaskuri
diagnostics-check-predicted-counter-detail = soittolistoja { $playlists }, kappaleita { $songs } (luottamus: { $confidence })
diagnostics-check-primitive-signal = Primitiivinen signaali
diagnostics-check-shape-mode = Muototila
diagnostics-check-shape-mode-detail = { $mode } (baseline-init-tyyppinen: { $baseline })
diagnostics-check-shared-analysis = Jaetut analyysitiedostot
diagnostics-check-shared-analysis-ok = jokaisella kappaleella on oma analyysitiedostonsa
diagnostics-check-shared-analysis-shared = { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
  } { $files ->
    [one] { $files } analyysitiedosto
   *[other] { $files } analyysitiedostoa
  }
diagnostics-check-string-alignment = Kappale- ja albumimerkkijonojen kohdistus
diagnostics-check-string-alignment-misaligned = { $count ->
    [one] { $count } rivi
   *[other] { $count } riviä
  }
diagnostics-check-string-alignment-ok = Kaikki UTF-16- ja pitkät ASCII-merkkijonopaikat ovat 4 tavun kohdistuksessa
diagnostics-check-unresolved-playlists = Ratkeamattomat soittolistat
diagnostics-check-unresolved-playlists-detail = { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
  }
diagnostics-check-yes = kyllä
diagnostics-complete = Diagnostiikka valmis ({ $ms } ms)
diagnostics-duration = Valmistui { $ms } ms:ssa
diagnostics-group-databases = Tietokannat
diagnostics-group-drive = Asema
diagnostics-group-library = Kirjasto
diagnostics-group-low-level = Matala taso
diagnostics-health-good = USB:n kunto: hyvä
diagnostics-health-issues = USB:n kunto: ongelmia löytyi
diagnostics-health-warnings = USB:n kunto: varoituksia
diagnostics-matched-percent = { $matched } ({ $percent } %)
diagnostics-overview-drive-layout = Osioitu tai alustettu tavalla, jota kaikki soittimet eivät lue. Jos soitin pyytää alustamaan tämän USB:n tai ei näytä sitä, alusta se uudelleen kohdan Osiointi ja tiedostojärjestelmä mukaan.
diagnostics-overview-edb-unreadable = Uudempien soittimien lukemaa tietokantaa ei voi avata, joten ne eivät välttämättä näytä tämän USB:n musiikkia.
diagnostics-overview-pdb-unreadable = Soitintietokanta puuttuu tai sitä ei voi lukea, joten nämä soittimet eivät näytä mitään musiikkia.
diagnostics-progress-checking-analysis-references = USB: Tarkistetaan analyysiviittauksia
diagnostics-progress-checking-contents-integrity = USB: Tarkistetaan sisällön eheyttä (vain tietokannat)
diagnostics-progress-checking-database-access = USB: Tarkistetaan tietokantojen käytettävyyttä
diagnostics-progress-checking-pdb-integrity = USB: Tarkistetaan PDB:n eheyttä
diagnostics-progress-comparing-playlist-sources = USB: Verrataan soittolistalähteitä
diagnostics-section-analysis = Analyysi
diagnostics-section-drive-format = Osiointi ja tiedostojärjestelmä
diagnostics-section-edb = eDB
diagnostics-section-engine = Engine DJ
diagnostics-section-page-format = Sivumuoto
diagnostics-section-pdb = PDB
diagnostics-section-player-counters = Soitinlaskurit
diagnostics-status-fail = FAIL
diagnostics-status-pass = PASS
diagnostics-status-warn = WARN
diagnostics-warning-bpm-key-mismatch = BPM/sävellaji eroaa PDB:n ja eDB:n välillä: { $path }
diagnostics-warning-folder-edb-only = { $folder }: tyhjä kansio vain eDB:ssä, puuttuu PDB:stä
diagnostics-warning-folder-pdb-only = { $folder }: tyhjä kansio vain PDB:ssä, puuttuu eDB:stä
diagnostics-warning-playlist-edb-only = { $playlist }: vain eDB:ssä ({ $count ->
    [one] { $count } merkintä
   *[other] { $count } merkintää
  })
diagnostics-warning-playlist-unresolved = { $playlist }: { $resolved }/{ $total } merkintää ratkeaa ({ NUMBER($percent) } %)
diagnostics-warning-shared-analysis = jaettu analyysitiedosto: { $path }, käyttää { $tracks }
diagnostics-warning-string-misalignment = kohdistamaton merkkijonopaikka: { $row }
diagnostics-warning-unindexed-audio = indeksoimaton äänitiedosto: { $path }
error-file-not-found = Tiedostoa ei löytynyt: { $path }
job-check-usb-files-completed = USB: Tiedostotarkistus valmis
job-check-usb-files-started = USB: Tarkistetaan tiedostoja
job-repair-usb-diagnostics-completed = USB: Korjaus valmis
job-run-usb-diagnostics-completed = USB: Diagnostiikka valmis
job-run-usb-diagnostics-started = USB: Ajetaan diagnostiikkaa

## mitä korjaus löysi

repair-issue-app-analysis = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
  } sellaisen analyysitiedoston kanssa, jonka tämä sovellus kirjoitti ja joka on vanhentunut
repair-issue-inconsistent-footers = { $count ->
    [one] { $count } PDB-datasivu
   *[other] { $count } PDB-datasivua
  }, joiden u5/num_rl eivät vastaa tranrf-arvoa (rekordbox 6 kaatuu tai menettää soittolistansa seuraavassa viennissä)
repair-issue-damaged-page-headers = { $count ->
    [one] { $count } PDB-datasivu
   *[other] { $count } PDB-datasivua
  }, joilla on virheelliset sivuliput tai elävien rivien määrä, joka ei vastaa rivialatunnistetta (kaatuneen rekordbox-kirjoituksen jäljiltä)
repair-issue-ec-conflict = { $count ->
    [one] { $count } taulu
   *[other] { $count } taulua
  }, jonka empty_candidate osoittaa toisen taulun datasivulle (hylätään vioittuneena — aliaskirjoitusosoitin)
repair-issue-damaged-playlists = { $count ->
    [one] { $count } soittolistarivi
   *[other] { $count } soittolistariviä
  } vaurioittanut kaatunut rekordbox-kirjoitus
repair-issue-empty-duplicate-playlists = { $count ->
    [one] { $count } tyhjä PDB-soittolista
   *[other] { $count } tyhjää PDB-soittolistaa
  }, jolla on sellaisen soittolistan nimi, jossa on kappaleita
repair-issue-truncated-tables = { $count ->
    [one] { $count } taulu
   *[other] { $count } taulua
  }, jonka ilmoittama viimeinen sivu on fyysisen tiedoston lopun ulkopuolella (keskeytynyt vienti jätti kasvuosoittimet kirjoitetun datan edelle)
repair-issue-torn-growth = PDB näyttää keskeytyneen lisäävän kirjoituksen merkkejä (USB irrotettu kesken viennin): { $count ->
    [one] { $count } empty_candidate-sivu
   *[other] { $count } empty_candidate-sivua
  } nollasta poikkeavalla roskalla tyhjän uudelleenkäytettävän sivun sijaan
repair-issue-torn-growth-tail = PDB näyttää keskeytyneen lisäävän kirjoituksen merkkejä (USB irrotettu kesken viennin): { $count ->
    [one] { $count } empty_candidate-sivu
   *[other] { $count } empty_candidate-sivua
  } nollasta poikkeavalla roskalla tyhjän uudelleenkäytettävän sivun sijaan, sekä koskaan täyttämätön tiedoston häntä next_unused_page-arvon yli
repair-issue-t19 = PDB:n historia-sivu (tt=19) ei vastaa USB:n kappaleita eikä nimeä (vanhemmat soittimet näyttävät 0 tai 1 kappaletta)
repair-issue-misaligned-tracks = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
  }, joilla on kohdistamaton UTF-16- tai pitkä ASCII-merkkijonopaikka (jäädyttää CDJ-laitteet tai aiheuttaa yhteysvirheitä selattaessa tai kappalelistaa avattaessa)
repair-issue-misaligned-albums = { $count ->
    [one] { $count } albumirivi
   *[other] { $count } albumiriviä
  }, joilla on kohdistamaton UTF-16-nimipaikka (jäädyttää CDJ-laitteet selattaessa)
repair-issue-artist-layout = { $count ->
    [one] { $count } esittäjän rivi
   *[other] { $count } esittäjän riviä
  }, jolla nimi on eri siirtymässä kuin rekordbox käyttää (Engine DJ -soittimet näyttävät esittäjän kappaleet ilman esittäjää; kohdistamaton UTF-16-nimi jäädyttää myös CDJ-laitteet selattaessa)
repair-issue-header = PDB:n otsakkeen yhteensopivuuskenttä 0x10..0x14 on { $value }
repair-issue-empty-analysis = { $count ->
    [one] { $count } tyhjä USB-analyysitiedosto
   *[other] { $count } tyhjää USB-analyysitiedostoa
  } löytyi
repair-issue-malformed-analysis = { $count ->
    [one] { $count } viallinen merkintä
   *[other] { $count } viallista merkintää
  } löytyi USBANLZ-hakemistosta
repair-issue-drive-layout = USB-aseman osiointi eroaa yhdestä MBR-osiosta, jonka tiedostojärjestelmä on FAT32 tai HFS+
repair-issue-bpm-key = { $count ->
    [one] { $count } äänitiedosto
   *[other] { $count } äänitiedostoa
  }, jonka rivit ovat eri mieltä BPM:stä tai sävellajista
repair-issue-shared-analysis = { $count ->
    [one] { $count } analyysitiedosto
   *[other] { $count } analyysitiedostoa
  } jaettuna kappaleille, jotka tarvitsevat omansa ({ $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
  })
repair-issue-missing-audio = { $count ->
    [one] { $count } kappaleviittaus
   *[other] { $count } kappaleviittausta
  } puuttuviin äänitiedostoihin Contents-hakemistossa
repair-issue-duplicate-audio = { $count ->
    [one] { $count } äänitiedosto
   *[other] { $count } äänitiedostoa
  } Contents-hakemistossa: indeksoimattomia kopioita saman kansion indeksoidusta tiedostosta
repair-issue-unindexed-audio = { $count ->
    [one] { $count } äänitiedosto
   *[other] { $count } äänitiedostoa
  } Contents-hakemistossa, joka puuttuu kanonisten polkujen indeksoidusta joukosta (PDB/eDB)
repair-issue-damaged-tracks = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
  } vaurioittanut kaatunut rekordbox-kirjoitus, ehjän kaksosen vieressä
repair-issue-damaged-tracks-no-twin = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
  } vaurioittanut kaatunut rekordbox-kirjoitus, ilman ehjää kaksosta
repair-issue-history-unshared = { $count ->
    [one] { $count } soitettu kappale
   *[other] { $count } soitettua kappaletta
  } vain toisessa tietokannassa
repair-issue-history-differs = soittohistoria eroaa tietokantojen välillä: { $pdb } istuntoa PDB:hen, { $edb } eDB:hen
repair-issue-history-uncomparable = soittohistoriaa ei voitu verrata: { $error }
repair-issue-strict-parity = { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
  } epäonnistuu tiukassa vastaavuudessa
repair-issue-folder-parity = { $count ->
    [one] { $count } tyhjä kansio
   *[other] { $count } tyhjää kansiota
  } vain toisessa tietokannassa

## analyysit ja korjaukset

repair-app-analysis-reason-grid = tahtiruudukko vanhassa 0.3.7-tiedostomuodossa
repair-app-analysis-reason-mp3-seek = ei MP3-hakuhakemistoa
repair-app-analysis-reason-repair-drawn = aiemman korjauksen piirtämä karkea aaltomuoto
repair-app-analysis-reason-shared = jakaa toisen kappaleen tiedoston
repair-app-analysis-reason-stretched = analyysi venytti aaltomuodon versioon 0.6.6 asti
repair-app-analysis-reason-track-path = ei kappalepolkua
repair-apply-complete = Korjauksen käyttö valmis: { $applied } käytetty, { $failed } epäonnistui ({ $ms } ms)
repair-apply-complete-refreshed = Korjauksen käyttö valmis: { $applied } käytetty, { $failed } epäonnistui ({ $ms } ms). Diagnostiikka päivitetty.
repair-check-group = Ääni- ja analyysitiedostot
repair-check-nothing-found = Ei löytynyt mitään
repair-check-nothing-found-detail = Repair USB:lla ei ole tällä USB:llä korjattavaa.
repair-check-section = Mitä Repair USB korjaa
repair-fix-app-analysis-description = Kappaleet, joiden analyysitiedoston tämän sovelluksen vanhempi versio kirjoitti ja joka on vanhentunut: { $count }. Jokainen saa puuttuvan osan: kirjaston aaltomuodon (piirretty sen äänestä, jos kappale ei ole kirjastossa) karkean tai venytetyn sijaan, oman tiedoston, jos se jakaa toisen kappaleen tiedoston, kappalepolun (PPTH), jolla soittimet täsmäävät, tahtiruudukon rekordboxin muodossa ja MP3-hakuhakemiston (PVBR). Kirjastokappale, jonka aaltomuotoa ei ole vielä piirretty, analysoidaan ensin. BPM, tahdit, cue-pisteet ja soittimien kirjoittamat tiedot säilyvät; rekordboxin omia analyysitiedostoja ei muuteta. Luettelo on tapahtumalokissa.
repair-fix-artist-layout-description = Koodaa uudelleen { $count ->
    [one] { $count } esittäjän rivi
   *[other] { $count } esittäjän riviä
  }
repair-fix-bpm-key-description = Anna jokaiselle kappaleen PDB- ja eDB-riville sen uusimman version BPM ja sävellaji, jotta jokainen soitin lukee saman BPM:n ja sävellajin: BPM analyysitiedoston tahtiruudukosta, sävellaji uusimmalta riviltä. Useasta rekordbox-kirjastosta viety USB sisältää yhdelle tiedostolle rivin kutakin kirjastoa kohden; uusin on eDB:n viimeisin rivi, muuten PDB:n. Analyysitiedostoja ei muuteta. Kappaleet ovat tapahtumalokissa.
repair-fix-damaged-playlists-description = { $count ->
    [one] { $count } soittolistarivi
   *[other] { $count } soittolistariviä
  }
repair-fix-damaged-tracks-description = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
  }
repair-fix-duplicate-copies-description = Äänitiedostot USB:llä, jotka eivät ole millään soittolistalla ja ovat tavu tavulta kopio saman kansion kappaleesta: { $count }. Poistaa jokaisen kopion; alkuperäinen kappale säilyttää soittolistansa, cue-pisteensä ja analyysinsä. Tiedostoluettelo on tapahtumalokissa.
repair-fix-ec-conflict-description = Taulut, joiden empty_candidate-osoitin osoittaa sivulle, jonka toinen taulu on jo ottanut datakäyttöön: { $count }. DJ-ohjelmisto validoi tämän invariantin ja ilmoittaa "database corrupted", kun se löytää ristiriidan. Korjaus siirtää jokaisen ristiriitaisen empty_candidate-arvon vapaalle sivulle fyysisen tiedoston ulkopuolelle ja päivittää otsakkeen next_unused_page-arvon.
repair-fix-empty-analysis-description = Luo puuttuvat tai tyhjät DAT/EXT/2EX-niput uudelleen, kun lähdeääni on löydettävissä.
repair-fix-empty-duplicate-playlists-description = { $count ->
    [one] { $count } tyhjällä PDB:n soittolistalla on
   *[other] { $count } tyhjällä PDB:n soittolistalla on
  }
repair-fix-flac-seek-description = Lukee jokaisen USB:n FLAC-tiedoston ja kirjoittaa hakuhakemiston (PVB2 .EXT-tiedostoon). Pitkillä kappaleilla noin 98 % merkinnöistä vastaa rekordboxin omia; loput ovat yhden kehyksen myöhemmin. Tahtiruudukot, cue-pisteet ja aaltomuodot säilyvät. Tiedostot, jotka eivät jäsenny puhtaasti, ohitetaan ja nimetään tapahtumalokissa.
repair-fix-footer-transaction-description = Kirjoittaa uudelleen u5/num_rl-alaotsaketiedot { $count ->
    [one] { $count } PDB-datasivulla
   *[other] { $count } PDB-datasivulla
  }
repair-fix-header-description = Paikkaa vain tavut 0x10..0x14 arvosta { $current } sisäänrakennettuun yhteensopivuusarvoon { $target }.
repair-fix-history-sync-description = Soittohistoriaistunnot, jotka vain toisella tietokannalla on tai jotka se on eri tavalla: { $pdb } PDB:hen, { $edb } eDB:hen. Soitetut kappaleet, jotka vain toisella tietokannalla on eikä millään soittolistalla ({ $tracks }), kopioidaan ensin toiselle kuten soittolistan kappaleet, jotta mikään istunto ei jätä niitä pois. Jokainen istunto kirjoitetaan toiseen tietokantaan niin kuin USB History sen näyttää: PDB:n kopio, jos siinä on kappaleita, muuten eDB:n. Kappaleet linkitetään tiedostopolulla, ei koskaan niiden numeroilla, jotka tietokannat antavat itse. eDB-istunto, jonka soitin kirjoitti PDB:n kappalenumeroilla, kirjoitetaan uudelleen PDB:n kopiosta samalla tavalla. PDB:hen tuleva istunto liitetään uusille sivuille, kuten soitin sen kirjoittaa.
repair-fix-missing-audio-description = Äänitiedostot, joita ei enää ole USB:llä: { $count }. Poistaa niiden kappaleet molemmista tietokannoista (kappale- ja sisältörivit, soittolistamerkinnät). Historia-soittolistalla olevat kappaleet säilyvät. Tiedostoluettelo on tapahtumalokissa.
repair-fix-page-headers-description = Palauttaa sivujen liput ja elävien rivien määrän { $count ->
    [one] { $count } PDB-datasivulla
   *[other] { $count } PDB-datasivulla
  }
repair-fix-rebuild-damaged-tracks-description = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
  }
repair-fix-relink-description = Kappaleet, jotka osoittavat puuttuvaan tiedostoon, vaikka sama kappale on USB:llä toisella nimellä tai toisessa kansiossa: { $count }. Osoittaa jokaisen löydettyyn tiedostoon; se säilyttää soittolistansa, cue-pisteensä ja analyysinsä. Luettelo on tapahtumalokissa.
repair-fix-strict-parity-description = Kerää epäonnistuvat soittolistat sekä eDB:stä että PDB:stä, yhdistää metatiedot molemmilta puolilta ja kirjoittaa molemmat tietokannat kertaalleen vientikirjoittimien kautta. { $summary }.
repair-fix-strict-parity-description-failed = Kerää epäonnistuvat soittolistat sekä eDB:stä että PDB:stä, yhdistää metatiedot molemmilta puolilta ja kirjoittaa molemmat tietokannat kertaalleen vientikirjoittimien kautta. Koeajo epäonnistui: { $error }.
repair-fix-string-alignment-description = Koodaa uudelleen { $count ->
    [one] { $count } kappale- tai albumirivi
   *[other] { $count } kappale- ja albumiriviä
  }
repair-fix-t19-description = tt=19-sivulla on yhä koskaan viemättömän USB:n yksi suljettu rivi, vanhemman version kirjoittamat kiinteät kaksi riviä tai ei USB-nimeä, vaikka USB:llä on nimi, joten vanhemmat soittimet laskevat 0 tai 1 kappaletta. Kirjoittaa sen uudelleen rekordboxin pitämäksi renkaaksi, jossa on rivi kutakin kappaletta kohden, USB:n nimellä, mallirivi säilyttäen, ja merkitsee sivun aktiiviseksi. Muita sivuja ei muuteta.
repair-fix-torn-growth-description = Vienti keskeytyi (esim. USB irrotettiin), kun rekordbox kasvatti PDB:tä: taulujen empty_candidate-sivut, jotka oli merkitty seuraavaksi kirjoituspaikaksi ({ $count }), eivät koskaan saaneet dataa, jolloin jäljelle jäi nollasta poikkeavaa roskaa tyhjän sivun sijaan, jota kirjoittaja vaatii ennen uudelleenkäyttöä. Tämä nollaa jokaisen sellaisen sivun ja laskee seqdb:n uudelleen. Tauluketjuihin, sivuhakemistoon ja transaktiohistoriaan ei kosketa. Tämä on rakenteellinen edellytys ja ajetaan aina ennen muita korjauksia, myös tiukan vastaavuuden päivitystä: vastaavuuden lisäävät kirjoitukset voivat kasvattaa tiedostoa, ja tämän korjauksen hännän katkaisuraja vanhenisi muuten ja katkaisisi juuri kirjoitetut kappaleet ja soittolistat.
repair-fix-torn-growth-description-tail = Vienti keskeytyi (esim. USB irrotettiin), kun rekordbox kasvatti PDB:tä: taulujen empty_candidate-sivut, jotka oli merkitty seuraavaksi kirjoituspaikaksi ({ $count }), eivät koskaan saaneet dataa, jolloin jäljelle jäi nollasta poikkeavaa roskaa tyhjän sivun sijaan, jota kirjoittaja vaatii ennen uudelleenkäyttöä, ja tiedosto jatkui next_unused_page-arvon yli täyttämättömällä sisällöllä. Tämä nollaa jokaisen sellaisen sivun, katkaisee koskaan täyttämättömän hännän ja laskee seqdb:n uudelleen. Tauluketjuihin, sivuhakemistoon ja transaktiohistoriaan ei kosketa. Tämä on rakenteellinen edellytys ja ajetaan aina ennen muita korjauksia, myös tiukan vastaavuuden päivitystä: vastaavuuden lisäävät kirjoitukset voivat kasvattaa tiedostoa, ja tämän korjauksen hännän katkaisuraja vanhenisi muuten ja katkaisisi juuri kirjoitetut kappaleet ja soittolistat.
repair-fix-truncated-description = Taulut, jotka ilmoittavat viimeisen sivun, jota ei fyysisesti ole tiedostossa: { $count } (lisäävä kirjoitus keskeytyi, kun tauluosoitinta oli jo siirretty mutta uusia sivuja ei ollut kirjoitettu levylle). Korjaus osoittaa taulun last/empty_candidate-kentät takaisin todelliselle viimeksi kirjoitetulle sivulle; sivujen sisältöön ei kosketa. Tämä on rakenteellinen edellytys ja ajetaan aina ennen muita korjauksia, myös tiukan vastaavuuden päivitystä.
repair-fix-unindexed-description = Äänitiedostot USB:llä, jotka eivät ole millään soittolistalla (esim. kun tietokannat on palautettu varmuuskopiosta): { $count }. Lisää jokaisen alla nimettyyn USB-soittolistaan ja käyttää uudelleen niiden analyysitiedostoja; mitään ei kopioida eikä poisteta. Tiedostoluettelo on tapahtumalokissa.
repair-log-applied = korjaus käytetty: { $outcome }
repair-log-failed = korjaus epäonnistui: { $outcome }
repair-log-skipped = korjaus ohitettu: { $outcome }
repair-name-needed-status = Repair USB tarvitsee nimen listattujen äänitiedostojen soittolistalle.
repair-outcome-applied = { $fix }: { $detail }
repair-outcome-detail-app-analysis = päivitetty { $updated ->
    [one] { $updated } analyysitiedosto
   *[other] { $updated } analyysitiedostoa
  }
repair-outcome-detail-bpm-key = päivitetty { $pdb ->
    [one] { $pdb } PDB-rivi
   *[other] { $pdb } PDB-riviä
  } { $rows ->
    [one] { $rows } eDB-rivi
   *[other] { $rows } eDB-riviä
  }
repair-outcome-detail-duplicate-copies = poistettu { $count ->
    [one] { $count } tiedosto
   *[other] { $count } tiedostoa
  }
repair-outcome-detail-empty-duplicate-playlists = poistettu { $count ->
    [one] { $count } tyhjä soittolista
   *[other] { $count } tyhjää soittolistaa
  }
repair-outcome-detail-fixed-skipped = korjattu { $fixed }, ohitettu { $skipped }
repair-outcome-detail-fixed-skipped-failed = korjattu { $fixed }, ohitettu { $skipped }, epäonnistui { $failed }
repair-outcome-detail-relinked = linkitetty uudelleen { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
  }
repair-outcome-detail-unindexed = lisätty { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
  }
repair-outcome-detail-unindexed-analysed = { $count } analysoitu äänestä
repair-outcome-detail-unindexed-notes = { $detail } ({ $notes })
repair-outcome-detail-unindexed-without-analysis = { $count } ilman analyysitiedostoja
repair-detail-fixed-tables = korjattu { $count ->
    [one] { $count } taulu
   *[other] { $count } taulua
  }
repair-detail-fixed-rows = korjattu { $count ->
    [one] { $count } rivi
   *[other] { $count } riviä
  }
repair-detail-patched-pages = paikattu { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
repair-detail-reset-sentinels = nollattu { $count ->
    [one] { $count } sentinel-sivu
   *[other] { $count } sentinel-sivua
  }
repair-detail-playlist-rows = PDB: korjattu { $count ->
    [one] { $count } soittolistarivi
   *[other] { $count } soittolistariviä
  }
repair-detail-zeroed-pages = nollattu { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
repair-detail-zeroed-pages-truncated = nollattu { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }, täyttämätön häntä katkaistu
repair-detail-damaged-track-merged = eDB: siirretty { $edb_moved } merkintää, pudotettu { $edb_dropped } kaksoiskappale, poistettu { $edb_deleted } riviä; PDB: siirretty { $pdb_moved } merkintää, pudotettu { $pdb_dropped } kaksoiskappale, poistettu { $pdb_deleted } riviä
repair-detail-damaged-track-rebuilt = PDB: rakennettu uudelleen { $pdb_rows ->
    [one] { $pdb_rows } kappalerivi
   *[other] { $pdb_rows } kappaleriviä
  }, poistettu { $pdb_removed ->
    [one] { $pdb_removed } kappalerivi
   *[other] { $pdb_removed } kappaleriviä
  }; eDB: rakennettu uudelleen { $edb_rows ->
    [one] { $edb_rows } kappalerivi
   *[other] { $edb_rows } kappaleriviä
  }, poistettu { $edb_removed ->
    [one] { $edb_removed } kappalerivi
   *[other] { $edb_removed } kappaleriviä
  }
repair-detail-t19-rewritten = kirjoitettiin tt=19-sivu uudelleen kappalemäärää varten
repair-detail-t19-already = vastaa jo kappalemäärää
repair-detail-header = kirjoitettiin 0x10..0x14 { $from }->{ $to }
repair-detail-removed-missing-audio = poistettu sisältörivit { $content }, playlist_content-rivit { $links }, PDB-soittolistamerkinnät { $entries }, PDB-kappalerivit { $tracks }
repair-detail-history-sync = soitettuja kappaleita kopioitu { $tracks }, istuntoja kirjoitettu { $sessions }
repair-outcome-failed = { $fix } epäonnistui: { $error }
repair-outcome-not-run = { $fix }: ei ajettu, korjattuja tietokantoja ei tallennettu
repair-outcome-not-saved = { $outcome } (ei tallennettu USB:lle)
repair-outcome-nothing-to-apply = { $fix }: ei käytettävää
repair-outcome-read-failed = PDB:n lukeminen epäonnistui, mitään ei käytetty: { $error }
repair-outcome-save-failed = Korjattujen tietokantojen tallentaminen USB:lle epäonnistui, USB:n tietokannat ovat ennallaan: { $error }
repair-progress-applied = USB: Korjauksen käyttö valmis
repair-progress-apply = USB: Korjataan
repair-progress-applying = USB: Käytetään { $fix }
repair-progress-applying-file = USB: Käytetään { $fix } — { $file }
repair-progress-backup = USB: Varmuuskopioidaan tietokannat ennen korjausta
repair-progress-backup-file = USB: Varmuuskopioidaan tietokannat ennen korjausta — { $file }
repair-progress-baseline = USB: Tarkistetaan tietokannat
repair-progress-collect = USB: Tarkistetaan ääni- ja analyysitiedostot
repair-progress-finished = USB: Valmis { $fix }
repair-progress-name-needed = USB: Odotetaan soittolistan nimeä
repair-progress-open = USB: Avataan korjauksen tietokannat
repair-progress-save = USB: Tallennetaan korjatut tietokannat
repair-unsupported-drive-layout = USB-asema on osioitu tai alustettu tavalla, jota kaikki soittimet eivät lue
repair-unsupported-history-audio = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
  }
repair-unsupported-history-audio-reason = Historia-soittolistalla olevia kappaleita ei poisteta. Kopioi tiedostot takaisin USB:lle (tapahtumaloki luettelee ne).
repair-unsupported-malformed-analysis = { $count ->
    [one] { $count } viallinen USBANLZ-merkintä
   *[other] { $count } viallista USBANLZ-merkintää
  }
repair-unsupported-malformed-analysis-reason = Nämä viittaavat USB:n analyysihakemiston vioittumiseen tai irrallisiin tiedostoihin. Tutki tapahtumalokin merkintöjä, joiden tunniste on 'analysis entry malformed', ja vie asianomaiset kappaleet uudelleen (tai rakenna USB:n analyysitiedot uudelleen).
repair-unsupported-no-audio = { $count ->
    [one] { $count } indeksoitu äänitiedosto
   *[other] { $count } indeksoitua äänitiedostoa
  }
repair-unsupported-no-audio-reason = Näyttää tietokantojen kopiolta ilman musiikkia. Kopioi äänitiedostot takaisin sen sijaan, että poistaisit jokaisen kappaleen.
repair-unsupported-seek-data = { $count } { $format } { $count ->
    [one] kappale
   *[other] kappaletta
  }
repair-unsupported-seek-data-reason = Hakuhakemistoa ei voi rakentaa näistä tiedostoista (tapahtumaloki nimeää jokaisen ja syyn). Vioittunut tiedosto tarvitsee ehjän kopion.
repair-warning-analysis-cancelled = ei analysoitu, analyysi peruutettiin: { $track }
repair-warning-analysis-separated = oma analyysitiedosto kappaleelle { $track }: { $path }
repair-warning-app-analysis = analyysitiedosto vanhentunut: { $track } ({ $reasons })
repair-warning-app-analysis-check-failed = tämän sovelluksen kirjoittamia analyysitiedostoja ei tarkistettu: { $error }
repair-warning-app-analysis-library-failed = analyysitiedostoa ei päivitetty: kirjasto ei voinut analysoida kappaletta { $track }
repair-warning-app-analysis-unreadable = analyysitiedostoa ei päivitetty: kappaleen { $track } ääntä ei voi analysoida
repair-warning-app-analysis-write-failed = analyysitiedostoa ei päivitetty kappaleelle { $track }: { $error }
repair-warning-beat-grid-not-constant = tahtiruudukkoa ei kirjoitettu uudelleen (ei tasatahtinen ruudukko): { $path }
repair-warning-bpm-key-mismatch = BPM/sävellaji eroaa: { $path } ({ $values })
repair-warning-damaged-playlist-name = kaatuneen rekordbox-kirjoituksen vaurioittama soittolistan nimi, jolle ei ole lähdettä palauttaa, nimetty uudelleen: { $name }
repair-warning-damaged-track = kaatuneen rekordbox-kirjoituksen vaurioittama kappalerivi, jolla ei ole ehjää kopiota yhdistää: { $path }
repair-warning-damaged-track-kept = kaatuneen rekordbox-kirjoituksen vaurioittama kappalerivi, musiikkitiedostoa ei löytynyt, säilytetty soittohistorian vuoksi vaurioituneet merkit pudottaen: { $path }
repair-warning-damaged-track-removed = kaatuneen rekordbox-kirjoituksen vaurioittama kappalerivi, musiikkitiedostoa ei löytynyt, poistettu: { $path }
repair-warning-duplicate-audio = kaksoisäänitiedosto: { $path } (kopio tiedostosta { $original })
repair-warning-duplicate-audio-removed = poistettu kaksoisäänitiedosto: { $path }
repair-warning-empty-analysis-audio-missing = korjaus ohitettu (tyhjä analyysi): lähdeääni puuttuu tiedostolle { $path } -> { $audio }
repair-warning-empty-analysis-length-unknown = korjaus epäonnistui (tyhjä analyysi): kappaleen pituus tuntematon tiedostolle { $audio }
repair-warning-empty-analysis-no-track = korjaus ohitettu (tyhjä analyysi): lähdeäänen yhdistämistä ei löytynyt tiedostolle { $path }
repair-warning-empty-analysis-unreadable = korjaus epäonnistui (tyhjä analyysi): lähdeäänen { $audio } analysointi ei onnistu
repair-warning-empty-analysis-write-failed = korjaus epäonnistui (tyhjä analyysi): { $path }: { $error }
repair-warning-empty-duplicate-playlist = tyhjä kaksoissoittolista: { $name }
repair-warning-half-written-playlist = kaatuneen rekordbox-kirjoituksen puoliksi kirjoittama soittolista, jolla on toisen soittolistan id, poistettu: { $name }
repair-warning-history-audio-missing = historia-kappaleen äänitiedosto puuttuu: { $path }
repair-warning-missing-audio = puuttuvan äänen viittaus: { $path }
repair-warning-missing-audio-edb-unavailable = korjaus ohitettu (puuttuva ääni): eDB:tä ei voi avata luku-kirjoitustilaan
repair-warning-missing-audio-scan-skipped = puuttuvan äänen haku ohitettu: Contents-hakemisto puuttuu tai on tyhjä (vain tietokannat -tilannekuva)
repair-warning-moved-audio = siirretty ääni: { $old } -> { $new }
repair-warning-playlist-id-shared = soittolistat, joilla on sama id kaatuneen rekordbox-kirjoituksen jälkeen, eikä mikään kerro kumpi on oikea: { $names }
repair-warning-relink-edb-unavailable = siirretyn äänen uudelleenlinkitys: eDB ei käytettävissä, vain PDB päivitettiin
repair-warning-save-failed = Korjattujen tietokantojen tallentaminen USB:lle epäonnistui: { $error }
repair-warning-seek-data-skipped-replace = { $format }-hakuhakemistoa ei lisätty ({ $reason }): { $path }; korvaa se ehjällä kopiolla
repair-warning-seek-data-skipped-report = { $format }-hakuhakemistoa ei lisätty ({ $reason }): { $path }; ilmoita tästä tiedostosta (muototiedot, ei ääntä), jotta sen hakuhakemistoa voidaan tukea
repair-warning-seek-data-unfixable-replace = { $format }-hakuhakemistoa ei voi lisätä ({ $reason }; korvaa se ehjällä kopiolla): { $path }
repair-warning-seek-data-unfixable-report = { $format }-hakuhakemistoa ei voi lisätä ({ $reason }; ilmoita tästä tiedostosta (muototiedot, ei ääntä), jotta sen hakuhakemistoa voidaan tukea): { $path }
repair-warning-shared-analysis = jaettu analyysitiedosto: { $path }, käyttää { $tracks }; pitää { $owner }
repair-warning-shared-analysis-no-owner = jaettu analyysitiedosto: { $path }, käyttää { $tracks }; ei minkään kappaleen pitämä (jokainen saa omansa)
repair-warning-unindexed-no-analysis = indeksoimattomalla äänellä ei ole analyysitiedostoja USB:llä: { $path }
repair-warning-unindexed-unreadable = indeksoimaton ääni ohitettu, lukukelvoton: { $path }: { $error }

## USB:n taustaväri ja soitinvalikko

usb-background-color-aqua = Turkoosi
usb-background-color-blue = Sininen
usb-background-color-default = Oletus
usb-background-color-error-no-edb = USB:n eDB:tä ei voi avata
usb-background-color-green = Vihreä
usb-background-color-no-place = Tällä USB:llä ei ole paikkaa taustavärille.
usb-background-color-numbered = väri { $color }
usb-background-color-orange = Oranssi
usb-background-color-pink = Pinkki
usb-background-color-purple = Violetti
usb-background-color-read-only = Tämä USB on kirjoitussuojattu, joten sen taustaväriä ei voi vaihtaa.
usb-background-color-red = Punainen
usb-background-color-set = Taustaväriksi asetettu { $color }
usb-background-color-two-colors = rekordbox asetti kaksi väriä: { $pdb } vanhemmille soittimille (PDB), { $edb } uudemmille soittimille ja rekordboxille (eDB). Värin valitseminen asettaa molemmat.
usb-background-color-unchanged = Taustaväri ennallaan
usb-background-color-yellow = Keltainen
usb-error-no-player-database = Tällä USB:llä ei ole soitintietokantaa. Vie sille soittolista tai valmistele se ensin.
usb-player-menu-error-cant-change = tämän USB:n soitinvalikkoa ei voi muuttaa: sillä ei ole eDB:tä eikä valikkorivejä PDB:ssä
usb-player-menu-error-cant-remove = Soitinvalikon kohdetta "{ $name }" (laji { $kind }) ei voi poistaa
usb-player-menu-error-no-edb = USB:n eDB:tä ei voi avata soitinvalikkoa varten
usb-player-menu-error-no-menu = tällä USB:llä ei ole soitinvalikkoa eDB:ssä eikä PDB:ssä
usb-player-menu-error-tables = eDB:stä puuttuvat menuItem/category-taulut
usb-player-menu-loaded = Soitinvalikko ladattu
usb-player-menu-unchanged = Soitinvalikko ennallaan
usb-player-menu-unnamed = Valikko { $kind }
usb-player-menu-updated = Soitinvalikko päivitetty
usb-player-menu-warning-databases-differ = PDB ja eDB näyttävät eri soitinvalikot. Näytetään eDB:n: seuraava valikkomuutos kirjoittaa sen molempiin.
usb-player-menu-warning-edb-write-failed = eDB:n kirjoitus epäonnistui ({ $error }); palautetaan eDB tilannekuvasta
usb-progress-resolving-root = USB: Selvitetään juurta

## Engine DJ

diagnostics-check-engine-missing-detail = Tarvitaan vain Denon Prime- ja Numark Mixstream -soittimille. Kytke tälle USB:lle "Engine DJ -kirjasto" ennen kuin käytät sitä sellaisella; muuten soitin tuo PDB:n itse ja analysoi jokaisen kappaleen uudelleen
diagnostics-check-engine-not-written = Ei vielä kirjoitettu: seuraava vienti kirjoittaa sen
diagnostics-check-engine-sync-behind = Kirjoitettu PDB:lle #{ $library }, USB:llä on #{ $pdb }. Soitin voi tuoda PDB:n uudelleen ja analysoida kappaleet itse. Seuraava vienti päivittää tämän
diagnostics-check-engine-sync-no-pdb = Kirjoitettu ilman PDB:tä: USB:llä ei ole sellaista, jonka soitin voisi tuoda
diagnostics-check-engine-sync-ok = Kirjoitettu PDB:lle #{ $pdb }
diagnostics-check-engine-upkeep-off = Pois tältä USB:ltä: tämä sovellus jättää sen Engine DJ -kirjaston ennalleen, joten sen muutokset eivät tavoita Denon Prime- ja Numark Mixstream -soittimia
diagnostics-check-engine-upkeep-on = Rakennetaan uudelleen aina, kun tämä sovellus muuttaa USB:tä
export-engine-not-written = Engine DJ -kirjastoa ei kirjoitettu: { $error }
export-engine-tracks-without-analysis = { $missing } / { $total ->
    [one] { $total } kappale
   *[other] { $total } kappaletta
  } ilman käyttökelpoista tahtiruudukkoa tai aaltomuotoa USB:llä; Engine-soitin analysoi ne itse ladattaessa
export-engine-written = Engine DJ -kirjasto kirjoitettu (kappaleita: { $tracks }, analysoitu: { $analyzed }, soittolistoja: { $playlists })
