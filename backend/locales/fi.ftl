# Suomenkielinen tekstiluettelo. Englanninkielinen lähde ja viitekommentit: en.ftl.
# Käännösohjeet: docs/TRANSLATING.md.
# Export tarkoittaa tikulle kopiointia; soittolistamerkintä ei ole tiedostokopio.

## status

# The link to the Event Log after a status line's result ("Playlist order saved | (2 warnings)").
# $count: how many warnings the operation logged; never 0, which shows no link.
status-warning-count = ({ $count ->
    [one] { $count } varoitus
   *[other] { $count } varoitusta
})

## usb

# The native folder dialog's title, from choosing a USB.
usb-root-dialog-title = Valitse USB-tikun juurikansio

# The status line after choosing a USB folder that's ready. $path: the folder.
usb-root-selected = USB-tikun juurikansio valittu: { $path }. Tarkistetaan tikkua...
# The status line after the USB selection is cleared.
usb-root-cleared = USB-tikun juurikansion valinta poistettu
# The same, with what the check noticed. $warnings: the warnings, joined with " | ".
usb-root-selected-with-warnings = USB-tikun juurikansio valittu: { $path } ({ $warnings }). Tarkistetaan tikkua...
# The status line for a writable folder without the rekordbox structure, and the hint beside Initialize.
usb-root-not-initialized = USB-tikku on valittu, mutta sitä ei ole valmisteltu. Jatka valitsemalla ”Luo USB-tikun kansiorakenne”.
usb-root-init-hint-missing-structure = USB-kansioon voi kirjoittaa, mutta ulkoisen kirjaston rakenne puuttuu
# $warnings: what the check found, joined with " | ".
usb-root-init-hint-missing-structure-with-warnings = USB-kansioon voi kirjoittaa, mutta ulkoisen kirjaston rakenne puuttuu ({ $warnings })
# The status line for a folder that can't be used, and the hint beside Initialize.
# $reason: what the check found, or usb-root-invalid-unknown.
usb-root-invalid = USB-tikun juurikansio ei kelpaa: { $reason }
usb-root-invalid-unknown = virheellinen USB-tikun juurikansio
usb-root-init-hint-not-ready = USB-kansio ei ole valmis valmisteltavaksi
# $warnings: what the check found, joined with " | ".
usb-root-init-hint-not-ready-with-warnings = USB-kansio ei ole valmis valmisteltavaksi ({ $warnings })
# The status line after Initialize USB Structure.
usb-initialized = USB-tikku valmisteltu
# The status lines after naming the drive. $name: the new name.
usb-drive-renamed = Aseman uudeksi nimeksi asetettu { $name }.
usb-drive-name-unchanged = Aseman nimi ei muuttunut.

# The progress bar while the job runs.
usb-progress-resolving-root = USB: Selvitetään juurikansiota
usb-progress-parsing-pdb = USB: Luetaan PDB:tä
usb-progress-reading-edb = USB: Luetaan eDB:tä
usb-progress-resolving-edb-candidates = USB: Selvitetään käytettävää eDB:tä
usb-progress-resolving-playlists = USB: Selvitetään soittolistoja
usb-progress-finalizing-playlist-import = USB: Viimeistellään soittolistojen tuontia
usb-progress-resolving-usb-root = USB: Selvitetään juurikansiota
usb-progress-backing-up-usb-databases = USB: Varmuuskopioidaan tietokantoja
usb-progress-order-edit-pdb = USB: Kirjoitetaan uusi järjestys PDB:hen
usb-progress-order-edit-edb = USB: Kirjoitetaan uusi järjestys eDB:hen
usb-progress-order-edit-verify = USB: Tarkistetaan järjestys molemmista tietokannoista
usb-progress-order-edit-write-back = USB: Tallennetaan tietokannat tikulle
usb-progress-order-edit-engine = USB: Päivitetään Engine DJ -kirjastoa
usb-progress-resolving-playlist-identifiers = USB: Selvitetään soittolistojen tunnisteita
usb-progress-analyzing-shared-tracks = USB: Analysoidaan soittolistoja ja niiden yhteisiä kappaleita
usb-progress-deleting-exclusive-track-files = USB: Poistetaan vain poistettavilla soittolistoilla olevien kappaleiden tiedostoja
usb-progress-cleaning-empty-directories = USB: Poistetaan tyhjiä kansioita
usb-progress-finalizing = USB: Viimeistellään
usb-progress-playlist-removal-completed = USB: Soittolista poistettu
usb-progress-reading-supplemental-databases = USB: Luetaan täydentäviä tietokantoja
usb-progress-building-track-index = USB: Muodostetaan kappalehakemistoa
usb-progress-resolving-history-entries = USB: Selvitetään historiatietoja
usb-progress-finalizing-history-import = USB: Viimeistellään historian tuontia

# The rename-drive dialog. $max: the longest name allowed.
usb-error-name-empty = Anna asemalle nimi.
usb-error-name-too-long = Aseman nimessä saa olla enintään { $max } merkkiä
# $name: the name typed. $other: the drive that has it.
usb-error-name-taken = Nimi ”{ $name }” on jo toisen aseman käytössä (”{ $other }”)
usb-error-read-only-init = USB-tikku on kirjoitussuojattu, joten sitä ei voi valmistella.
usb-error-no-player-database = Tällä USB-tikulla ei ole soitintietokantaa. Kopioi sille soittolista tai valmistele se ensin.
usb-error-no-pdb = Tällä USB-tikulla on vain eDB. Toiminto tarvitsee PDB:n. Tarkistus ja korjaus -osion Korjaa USB -toiminto voi luoda PDB:n eDB:n pohjalta.
# $id: the track's id in the USB's databases.
usb-error-track-not-found = kappaletta { $id } ei löydy USB-tikulta

# Removing a USB from the recent list (prune_usb_device) and its confirmation. $name: its name, or its folder when it has none.
usb-forget-title = Poistetaanko { $name } tältä tietokoneelta?
usb-forget-intro = Tältä tietokoneelta poistetaan:
usb-forget-nothing-kept = Tällä tietokoneella on tikusta vain merkintä luettelossa.
# $count: the tracks read from it that nothing else keeps.
usb-forget-tracks = { $count ->
    [one] { $count } tikulta luettu kappale
   *[other] { $count } tikulta luettua kappaletta
}
# $size: what its copies of the databases and its backups take. $backups: the backups.
usb-forget-cache = { $size } tietokantojen kopioita ja { $backups ->
    [0] ei varmuuskopioita
    [one] { $backups } varmuuskopio
   *[other] { $backups } varmuuskopiota
}
usb-forget-usb-backup-stays = Tikulla oleva uusin varmuuskopio säilyy.
# A recent USB this computer keeps nothing of (no staged databases or backups). $path: its folder.
usb-recent-no-cache-tooltip = { $path }: tällä tietokoneella ei ole kopioita tikun tietokannoista eikä varmuuskopioita
# A recent USB known only by what this computer keeps of it.
usb-recent-no-folder-tooltip = Tikun kansio ei ole tiedossa. Tässä näkyvät vain tietokoneelle tallennetut tiedot.
# $id: the entry's id.
usb-error-device-not-listed = { $id } ei ole enää viimeksi käytettyjen USB-tikkujen luettelossa

# Event Log warnings while connecting a USB (choosing its folder).
usb-warning-path-empty = USB-tikun polku on tyhjä
# $path: the folder chosen.
usb-warning-path-not-found = Polkua ei ole: { $path }
usb-warning-missing-vendor-root = Valmistajan juurikansio puuttuu
usb-warning-missing-contents = Sisältökansio puuttuu
usb-warning-read-only = USB-tikku vaikuttaa kirjoitussuojatulta: tuonti voi onnistua, mutta tikulle kopiointi ei
# Event Log warnings while reading the stick. $root: the USB's folder.
usb-warning-pdb-not-found-edb-only = PDB:tä ei löytynyt kansiosta { $root }; jatketaan pelkällä eDB:llä
usb-warning-pdb-not-found-db-fallback = PDB:tä ei löytynyt kansiosta { $root }; käytetään vain tietokannan varatietoja
usb-warning-edb-unreadable = eDB:tä ei voi lukea: se ei ole salaamaton SQLite-tietokanta eikä avaudu USB-tikun salausavaimella
# Event Log errors after changing the stick, when the changed database couldn't be copied
# back to it. $error: the reason, from the OS.
# The status line when the connected drive's name can't be read. $error: why it failed.
usb-name-check-failed = Aseman nimen tarkistus epäonnistui: { $error }
# The Event Log warning when the selected USB's audio formats can't be read. $error: why it failed.
usb-audio-formats-read-failed = USB-tikun äänimuotojen lukeminen epäonnistui: { $error }
# The status line when initializing the USB's folder structure fails. $error: why it failed.
usb-initialize-failed = Valmistelu epäonnistui: { $error }

## usb-playlists

# The USB Playlists panel's totals. $playlists: the stick's playlists. $tracks: their tracks together.
usb-playlists-summary = { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
}, { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
}
# The status line after reading the stick's playlists; a warning count may follow.
# $count: how many playlists were read.
usb-playlists-loaded = USB-tikun soittolistoja luettu: { $count }
# The progress bar when the read finishes. $summary: usb-playlists-summary.
usb-playlists-done = Valmis — { $summary }
# The status line after removing a playlist from the stick; a warning count may follow.
# $name: the playlist. $edb, $pdb: the rows removed from each database.
usb-playlists-removed = Soittolista poistettu USB-tikulta: { $name } [db { $edb }, pdb { $pdb }]

# The status line when a USB playlist is clicked.
# $name: the playlist's name. $count: how many tracks it has.
usb-playlists-selected = USB-tikun soittolista valittu: { $name } ({ $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
})

# What the dialog asks before removing a playlist from the stick.
# $name: the playlist's name.
usb-playlists-remove-confirm = Poistetaanko soittolista ”{ $name }” USB-tikulta?

# Event Log notes while reading or removing the stick's playlists.
# $count: how many playlists. $names: their names, comma-separated.
usb-playlists-warning-empty-source = { $count } soittolistassa ei ole yhtään kiinteää kappalemerkintää tikulle kopioitavissa tiedoissa: { $names }
# $count: tracks of the removed playlist kept because other playlists use them.
usb-playlists-warning-shared-tracks-kept = { $count ->
    [one] { $count } yhteinen kappale
   *[other] { $count } yhteistä kappaletta
} säilytetty (käytössä muilla soittolistoilla)
# $count: files the removal would have deleted that were already gone.
usb-playlists-warning-files-missing = { $count ->
    [one] { $count } tiedosto
   *[other] { $count } tiedostoa
} puuttui jo USB-tikulta
# $path: a file deleted from the stick with the playlist.
usb-playlists-warning-file-deleted = poistettu: { $path }
# Removing a playlist left a database unchanged. For the eDB, why it couldn't be opened is
# logged just before.
usb-playlists-warning-edb-removal-skipped = Soittolistan poisto eDB:stä ohitettu: eDB:tä ei voitu avata
# The status line when removing a playlist from the USB fails. $error: why it failed.
usb-playlists-remove-failed = Soittolistan poisto USB-tikulta epäonnistui: { $error }

# The USB view's order edit (Edit order → drag or sort → Save order).
# The line beside the buttons while editing. $count: playlists whose track order changed.
usb-order-edit-editing = Järjestyksen muokkaus: ei vielä muutoksia
usb-order-edit-editing-changed = Järjestyksen muokkaus: { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
} muutettu
usb-order-edit-editing-list-changed = Järjestyksen muokkaus: soittolistojen järjestystä muutettu
usb-order-edit-editing-list-and-changed = Järjestyksen muokkaus: soittolistojen järjestystä ja { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
} muutettu
# Status lines after starting, saving and cancelling the edit.
usb-order-edit-started = Muokkaa järjestystä raahaamalla soittolistoja ja kappaleita tai järjestämällä soittolista sarakkeen mukaan. Muutokset kirjoitetaan vasta, kun valitset Tallenna järjestys.
usb-order-edit-saved = Järjestys tallennettu USB-tikulle
usb-order-edit-unchanged = Järjestys ei muuttunut: ei tallennettavaa
usb-order-edit-cancelled = Järjestyksen muutokset hylätty
# Why an order edit command was refused.
usb-order-edit-not-active = Tämän USB-tikun järjestystä ei muokata parhaillaan
usb-order-edit-move-into-playlist = Kohteita voi siirtää kansioihin, mutta ei soittolistojen sisään
usb-order-edit-move-into-itself = Kansiota ei voi siirtää itsensä tai oman alikansionsa sisään
usb-order-edit-move-name-taken = Kohteessa on jo soittolista tai kansio nimeltä ”{ $name }”
usb-order-edit-saving = Uutta järjestystä tallennetaan USB-tikulle. Odota tallennuksen valmistumista.
usb-write-busy = USB-tikulle kirjoitetaan jo. Yritä uudelleen, kun kirjoitus on valmis.
usb-order-edit-read-only = Tälle USB-tikulle ei voi kirjoittaa, joten sen järjestystä ei voi muuttaa
# Edit order's tooltip until the USB check of the selected USB has finished.
usb-order-edit-checking = Odota USB-tikun tarkistuksen valmistumista.
# Edit order's tooltip while the USB check says some players show the playlists differently.
usb-order-edit-needs-repair = Osa soittimista näyttää tämän USB-tikun soittolistat eri tavalla, joten uutta järjestystä ei voi tallentaa. Suorita ensin Korjaa USB kohdassa Tarkistus ja korjaus.
usb-order-edit-history-refused = Historialistan järjestys on soittojärjestys, eikä sitä voi muuttaa
# $id: the row that isn't in the playlist.
usb-order-edit-track-not-found = Kappale { $id } ei ole tällä USB-tikun soittolistalla
usb-order-edit-edb-open-failed = USB-tikun eDB:tä ei voitu avata. Mitään ei tallennettu.
usb-edb-checkpoint-failed = eDB:n muutosten kirjoittaminen ei valmistunut. Mitään ei tallennettu.
# Saving the order failed. $error: why.
usb-order-edit-save-failed = Järjestyksen tallennus epäonnistui: { $error }
# The save's check found the PDB and the eDB in a different order after writing; nothing was saved.
# $playlists: the playlists, comma-separated.
usb-order-edit-folder-missing = Kohdetta ”{ $item }” ei voi siirtää kansioon ”{ $folder }”: USB-tikun { $database } ei sisällä kyseistä kansiota. Tikulle ei tallennettu mitään. Suorita Korjaa USB kohdassa Tarkistus ja korjaus ja tallenna järjestys uudelleen.
usb-order-edit-verify-failed = Uusi järjestys on erilainen PDB:ssä ja eDB:ssä seuraavilla soittolistoilla: { $playlists }. Tikulle ei tallennettu mitään. Suorita Korjaa USB kohdassa Tarkistus ja korjaus ja tallenna järjestys uudelleen.
# A save wrote one database and then failed on the other. $saved, $failed: "PDB" or "eDB".
# $error: why.
# Event Log: a playlist whose PDB holds a track twice keeps its PDB order. $playlist: its id.
usb-order-edit-warning-pdb-duplicates = Soittolistan { $playlist } järjestystä ei muutettu PDB:ssä, koska sama kappale on siinä kahdesti (Korjaa USB kohdassa Tarkistus ja korjaus korjaa tämän)

## usb-history

# The USB History panel's totals.
# $sessions: how many history sessions the stick has. $tracks: how many tracks they hold together.
usb-history-summary = { $sessions ->
    [one] { $sessions } soittokerta
   *[other] { $sessions } soittokertaa
}, { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
}

# The status line after reading the stick's history; a warning count may follow.
# $sessions: how many sessions were read.
usb-history-loaded = USB-tikun soittokertojen historiaa luettu: { $sessions }
# Heading above a USB history session's track list. $name: the session's name.
# $databases: the database that has the session, "PDB" or "eDB", or usb-history-source-both.
usb-history-heading = { $name } ({ $databases })
# The $databases above for a session that's in both the PDB and the eDB.
usb-history-source-both = Molemmat tietokannat
# Event Log warning when the stick has no PDB. $root: the USB's folder.
usb-history-warning-pdb-not-found = PDB:tä ei löytynyt kansiosta { $root }; historian tuonti tarvitsee PDB:n

## usb-player-menu

# Status lines after reading or changing the player menu.
usb-player-menu-loaded = Soitinvalikko ladattu
usb-player-menu-updated = Soitinvalikko päivitetty
usb-player-menu-unchanged = Soitinvalikko ennallaan
# A menu item the databases give no name. $kind: its kind number.
usb-player-menu-unnamed = Valikko { $kind }

usb-player-menu-error-no-edb = USB-tikun eDB:tä ei voi avata soitinvalikkoa varten
usb-player-menu-error-tables = eDB:stä puuttuvat menuItem/category-taulut
usb-player-menu-error-no-menu = tällä USB-tikulla ei ole soitinvalikkoa eDB:ssä eikä PDB:ssä
usb-player-menu-error-cant-change = tämän USB-tikun soitinvalikkoa ei voi muuttaa: sillä ei ole eDB:tä eikä valikkorivejä PDB:ssä
# $name: the menu item. $kind: its number in the databases.
usb-player-menu-error-cant-remove = Soitinvalikon kohdetta "{ $name }" (laji { $kind }) ei voi poistaa
# Event Log notes for the player menu.
usb-player-menu-warning-databases-differ = PDB ja eDB näyttävät eri soitinvalikot. Näytetään eDB:n: seuraava valikkomuutos kirjoittaa sen molempiin.
# $error: the reason. The menu change is then refused.
usb-player-menu-warning-edb-write-failed = eDB:n kirjoitus epäonnistui ({ $error }); palautetaan eDB tilannekuvasta

## usb-background-color

# The first background colour chip; the others are the ui-colour names.
usb-background-color-default = Oletus
# A colour number with no name. $color: the number.
usb-background-color-numbered = väri { $color }
# The note when the two databases hold different colours. $pdb, $edb: the colours' names.
usb-background-color-two-colors = rekordbox asetti kaksi väriä: { $pdb } vanhemmille soittimille (PDB), { $edb } uudemmille soittimille ja rekordboxille (eDB). Värin valitseminen asettaa molemmat.
# The note when no colour can be set.
usb-background-color-no-place = Tällä USB-tikulla ei ole paikkaa taustavärille.
usb-background-color-read-only = Tämä USB-tikku on kirjoitussuojattu, joten sen taustaväriä ei voi vaihtaa.
# Status lines after choosing a colour. $color: its name.
usb-background-color-set = Taustaväriksi asetettu { $color }
usb-background-color-unchanged = Taustaväri ennallaan

usb-background-color-error-no-edb = USB-tikun eDB:tä ei voi avata
# The status line when the USB's player background colour can't be read. $error: why it failed.
usb-background-color-read-failed = Taustavärin lukeminen epäonnistui: { $error }

## usb-audio-formats

# The USB audio formats list's hint; usb-settings-read-only is the hint of every USB setting when
# the stick can't be written.
usb-audio-formats-hint = Tälle USB-tikulle kopioitavan äänen tiedostomuodot · aseta ensisijaisuusjärjestys raahaamalla
usb-settings-read-only = USB-tikku on kirjoitussuojattu
# The tooltip of the only ticked format, which can't be unticked.
usb-audio-formats-last-ticked = Vähintään yhden tiedostomuodon on oltava valittuna

usb-audio-formats-error-read-only = USB-tikku on kirjoitussuojattu, joten sen äänimuotoja ei voi muuttaa
# The status line when an audio format ticked or unticked for the USB can't be saved.
# $error: why it failed.
usb-audio-formats-save-failed = USB-tikun äänimuotojen tallennus epäonnistui: { $error }

## usb-engine-library

# The USB's "Engine DJ library" checkbox: its hint (usb-settings-read-only when the stick can't be written).
usb-engine-library-hint = Luodaan uudelleen aina, kun sovellus muuttaa USB-tikkua. Näin soittimet käyttävät sen beatgridejä, cue-pisteitä ja soittolistoja ilman uutta analyysia.
usb-engine-library-error-read-only = USB-tikku on kirjoitussuojattu, joten sen Engine DJ -kirjaston asetusta ei voi muuttaa
# The status line when the setting can't be saved. $error: why it failed.
usb-engine-library-save-failed = Engine DJ -kirjaston asetuksen tallennus epäonnistui: { $error }
usb-engine-firmware-auto-found = Automaattinen säilyttää tikulla olevan kirjaston version: { $players }
usb-engine-firmware-auto-new = Automaattinen kirjoittaa Engine 4.1:lle ja uudemmille. Valitse Engine 3 tai 4.0 soittimille, joita ei ole päivitetty 4.1:een
usb-engine-firmware-new-hint = Engine 3- ja 4.0-soittimet eivät pysty lukemaan sitä
usb-engine-firmware-old-hint = Engine 4.1 tai uudempi soitin muuntaa sen, kun se lukee sen ensimmäisen kerran. Sen jälkeen Engine 3- ja 4.0-soittimet eivät pysty lukemaan sitä, ennen kuin tämä sovellus kirjoittaa sen uudelleen
# The warning when the stick was written but its app-version stamp couldn't be, so the next
# version can't tell which app last wrote it. $error: why it failed.
usb-app-version-stamp-failed = USB-tikku kirjoitettiin, mutta siihen ei voitu merkitä kirjoittanutta sovellusversiota: { $error }

## backups

# The Backups list's count. $count: how many backups.
backups-summary = { $count ->
    [one] { $count } varmuuskopio
   *[other] { $count } varmuuskopiota
}
backups-empty = Ei vielä varmuuskopioita.
# What a backup holds, for the texts below.
backups-files-both = eDB ja PDB
backups-files-edb = eDB
backups-files-pdb = PDB
backups-files-none = Varmuuskopio
# A backup's details: where it is, and the playlists the stick had.
backups-on-usb = USB-tikulla
backups-on-computer = Tällä tietokoneella
# $count: the stick's playlists when the backup was taken.
backups-playlists = { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
}
# The dialogs before restoring and deleting. $files: backups-files-*. $time: when it was taken.
backups-restore-confirm = Palautetaanko { $files } varmuuskopiosta, joka on otettu { $time }? Nykyisistä tiedostoista tehdään ensin varmuuskopio.
backups-delete-confirm = Poistetaanko tämä varmuuskopio ({ $files }) pysyvästi?
# Status lines after restoring and deleting. $files: backups-files-*.
backups-restored = Palautettu varmuuskopiosta: { $files }
backups-deleted = Varmuuskopio poistettu: { $files }
# Why a backup was taken, as the list shows it.
backups-reason-export = Ennen tikulle kopiointia
backups-reason-export-mirror = Ennen tikulle kopiointia (peilaava)
backups-reason-export-additive = Ennen tikulle kopiointia (lisäävä)
backups-reason-playlist-reorder = Ennen soittolistan järjestyksen muuttamista
backups-reason-order-edit = Ennen järjestyksen muokkausta
backups-reason-playlist-removal = Ennen soittolistan poistoa
backups-reason-menu-update = Ennen valikon päivitystä
backups-reason-background-color = Ennen taustavärin vaihtamista
backups-reason-repair = Ennen korjausta
backups-reason-restore = Ennen palautusta

# $backup: the backup's timestamp.
backups-error-not-found = varmuuskopiota ei löydy: { $backup }

# Event Log notes when a command backs up the USB's databases before changing them.
# $file: the backup file's name.
backups-note-written = Varmuuskopio: { $file }
# $error: the reason, from the OS.
backups-warning-folder-failed = Varmuuskopiointi ohitettu: varmuuskopiokansion luominen epäonnistui: { $error }
# $file: the database: PDB or eDB.
backups-warning-copy-failed = Tiedoston { $file } varmuuskopiointi epäonnistui: { $error }
# Status lines when restoring or deleting a backup fails. $error: why it failed.
backups-restore-failed = Palautus epäonnistui: { $error }
backups-delete-failed = Poisto epäonnistui: { $error }

## diagnostics

# The badge on the USB diagnostics report, for its overall result.
diagnostics-status-pass = OK
diagnostics-status-warn = VAROITUS
diagnostics-status-fail = VIRHE
# The USB health dots' tooltip after diagnostics ran, for the same results.
diagnostics-health-good = USB-tikun kunto: hyvä
diagnostics-health-warnings = USB-tikun kunto: varoituksia
diagnostics-health-issues = USB-tikun kunto: ongelmia löytyi
# The status line after diagnostics, and the report's header. $ms: how long it took, in milliseconds.
diagnostics-complete = Diagnostiikka valmis ({ $ms } ms)
diagnostics-duration = Valmistui { $ms } ms:ssa

# The diagnostics report's boxes, and the columns in them.
diagnostics-group-databases = Tietokannat
diagnostics-group-library = Kirjasto
diagnostics-group-low-level = Tekninen rakenne
diagnostics-group-drive = Asema
diagnostics-section-pdb = PDB
diagnostics-section-edb = eDB
diagnostics-section-engine = Engine DJ
diagnostics-section-analysis = Analyysi
diagnostics-section-player-counters = Soitinlaskurit
diagnostics-section-page-format = Sivumuoto
diagnostics-section-drive-format = Osiointi ja tiedostojärjestelmä

diagnostics-area-playlists = Soittolistat
diagnostics-area-track-details = Kappaleen tiedot

diagnostics-overview-pdb-unreadable = Soitintietokanta puuttuu tai sitä ei voi lukea, joten nämä soittimet eivät näytä mitään musiikkia.
diagnostics-overview-edb-unreadable = Uudempien soittimien lukemaa tietokantaa ei voi avata, joten ne eivät välttämättä näytä tämän USB-tikun musiikkia.
# The "Denon / Numark players" row's button: writes the library now.
diagnostics-action-engine-write = Kirjoita Engine DJ -kirjasto nyt
diagnostics-overview-drive-layout = Osioitu tai alustettu tavalla, jota kaikki soittimet eivät lue. Jos soitin pyytää alustamaan tämän USB-tikun tai ei näytä sitä, alusta se uudelleen kohdan Osiointi ja tiedostojärjestelmä mukaan.

# The USB health card (`usb_health_summary`): one headline, what the user will notice at the
# player, and one action.
usb-health-ready = Valmis soitettavaksi
usb-health-needs-repair = USB-tikku tarvitsee korjausta
usb-health-needs-attention = Vaatii huomiotasi
# Under "This USB needs repair" when the two databases disagree.
usb-health-consequence-library = Osa soittimista näyttää eri kirjaston kuin toiset.
usb-health-consequence-damage = Soittimet voivat jumittua tai menettää soittolistoja, kunnes tämä korjataan.
# Next to the Repair USB button.
usb-health-repair-backup = Varmuuskopio tehdään ensin.
# The block shown until Check files has run.
usb-health-unchecked = Ääni- ja aaltomuototiedostoja ei ole tarkistettu, koska se on hidasta.
usb-health-unchecked-repair = Korjaa USB tarkistaa ja korjaa ne joka tapauksessa. Tarkista tiedostot etsii:
usb-health-unchecked-ready = Tarkista tiedostot etsii:
usb-health-unchecked-audio = puuttuvia, siirrettyjä tai kahdesti kopioituja äänitiedostoja ja tiedostoja, jotka eivät näy soittimilla
usb-health-unchecked-waveforms = vääränlaisia tai tyhjiä aaltomuotoja
usb-health-unchecked-bpm = BPM- tai sävellajitietoja, jotka eivät vastaa beatgridiä
# A line with its own button: the Engine DJ library is behind.
usb-health-engine-behind = Engine DJ -kirjasto ei ole ajan tasalla. Se päivitetään seuraavan tikulle kopioinnin yhteydessä.
# "Needs your attention": what Repair USB can't fix, as instructions.
usb-attention-no-database = Tällä USB-tikulla ei ole soitintietokantaa. Kopioi sille ensin musiikkia.
# After a repair: what it changed, in the symptom lines' words. $line: a symptom line.
usb-repaired-line = Korjattu: { $line }
# $line: a symptom line the repair couldn't fix.
usb-repair-failed-line = Ei korjattu: { $line }
# $count: playlist entries removed because their audio file is missing.
usb-repaired-missing-audio-removed = { $count ->
    [one] Poistettu tietokannoista { $count } kappale, jonka äänitiedosto puuttuu.
   *[other] Poistettu tietokannoista { $count } kappaletta, joiden äänitiedosto puuttuu.
}
# $count: duplicate audio files deleted from the USB.
usb-repaired-duplicates-deleted = { $count ->
    [one] Poistettu USB-tikulta { $count } ylimääräinen äänitiedosto.
   *[other] Poistettu USB-tikulta { $count } ylimääräistä äänitiedostoa.
}
# The name dialog Repair USB opens first. $count: the unlisted audio files.
usb-repair-name-needed = { $count ->
    [one] Tällä USB-tikulla on { $count } äänitiedosto, jota mikään soitin ei listaa. Korjaa USB lisää sen uuteen soittolistaan, jotta se löytyy ja soi. Nimeä soittolista tai pidä ehdotettu nimi.
   *[other] Tällä USB-tikulla on { $count } äänitiedostoa, joita mikään soitin ei listaa. Korjaa USB lisää ne uuteen soittolistaan, jotta ne löytyvät ja soivat. Nimeä soittolista tai pidä ehdotettu nimi.
}

# One symptom line per finding: what the user will notice at the player.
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
usb-symptom-playlist-tracks = { $count } soittolistan kappaleet vaihtelevat soittimen mukaan.
usb-symptom-playlist-order = { $count } soittolistan soittojärjestys vaihtelee soittimen mukaan.
usb-symptom-playlist-position = { $count } soittolistan paikka luettelossa vaihtelee soittimen mukaan.
usb-symptom-duplicate-entries = { $count } soittolistassa kappale tai soittolista näkyy kahdesti osalla soittimista.
usb-symptom-tracks-missing = { $count ->
    [one] { $count } kappale puuttuu osalta soittimista.
   *[other] { $count } kappaletta puuttuu osalta soittimista.
}
usb-symptom-track-count = Osa soittimista näyttää väärän kappalemäärän.
usb-symptom-history = { $count } soittokerran historia puuttuu osalta soittimista.
usb-symptom-track-details = { $count } kappaleen tiedot (artisti, albumi, kansikuva…) vaihtelevat soittimen mukaan.
usb-symptom-bpm-key = { $count } kappaleen BPM tai sävellaji vaihtelee soittimen mukaan.
usb-symptom-missing-text = { $count } kappaleen tekstit puuttuvat tai näkyvät virheellisesti osalla soittimista.
usb-symptom-missing-audio = Kappaleita, joita ei voi soittaa puuttuvan äänitiedoston vuoksi: { $count }.
usb-symptom-moved-audio = Kappaleita, joita ei voi soittaa siirretyn tai uudelleen nimetyn äänitiedoston vuoksi: { $count }.
usb-symptom-duplicate-audio = { $count ->
    [one] { $count } äänitiedosto on tikulla kahdesti.
   *[other] { $count } äänitiedostoa on tikulla kahdesti.
}
usb-symptom-unlisted-audio = { $count ->
    [one] { $count } äänitiedosto tikulla ei näy soittimilla.
   *[other] { $count } äänitiedostoa tikulla ei näy soittimilla.
}
usb-symptom-empty-analysis = { $count ->
    [one] { $count } kappaleelta puuttuu aaltomuoto tai beatgrid.
   *[other] { $count } kappaleelta puuttuu aaltomuoto tai beatgrid.
}
usb-symptom-wrong-analysis = { $count } kappaleen aaltomuoto tai beatgrid näkyy väärin.
usb-symptom-irregular = Soitintietokantojen rakenne poikkeaa osittain odotetusta. Työpöydän DJ-ohjelmat saattavat ilmoittaa siitä.

# The diagnostics report's checks: each check's label, then what it found. The words in
# code style (num_rl, nrs, u5, page_flags, tranrf, empty_candidate, playlist_tree, ACTV,
# repair_usb_diagnostics) are the PDB format's own names: keep them as they are.
diagnostics-check-pdb-exists = PDB on olemassa
diagnostics-check-pdb-exists-found = Löytyi
diagnostics-check-pdb-parseable = PDB jäsentyy
# $error: why reading failed, in English.
diagnostics-check-pdb-parseable-error = Jäsennysvirhe: { $error }
# What the PDB holds. $tracks, $artists, $albums, $genres, $labels, $keys, $artworks: its rows of each.
diagnostics-check-pdb-parseable-counts = { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
}, { $artists ->
    [one] { $artists } artisti
   *[other] { $artists } artistia
}, { $albums ->
    [one] { $albums } albumi
   *[other] { $albums } albumia
}, { $genres ->
    [one] { $genres } genre
   *[other] { $genres } genreä
}, { $labels ->
    [one] { $labels } levymerkki
   *[other] { $labels } levymerkkiä
}, { $keys ->
    [one] { $keys } sävellaji
   *[other] { $keys } sävellajia
}, { $artworks ->
    [one] { $artworks } kansikuva
   *[other] { $artworks } kansikuvaa
}
diagnostics-check-pdb-header = PDB:n otsakkeen yhteensopivuus
# $value: the number in the file header.
diagnostics-check-pdb-header-value = arvo { $value } tavuissa 0x10..0x14
diagnostics-check-pdb-header-unknown = arvo { $value } tavuissa 0x10..0x14; odotettiin tunnettua yhteensopivaa arvoa
diagnostics-check-pdb-page-headers = PDB:n sivujen otsakkeet
diagnostics-check-pdb-page-headers-valid = u5, page_flags ja tranrf ovat kelvollisia kaikilla datasivuilla
# The parts. $count: the pages.
diagnostics-check-pdb-page-headers-damaged = { $count } sivulla on virheellinen page_flags-arvo tai käytössä olevien rivien määrä
diagnostics-check-pdb-page-headers-footer = { $count } sivulla u5/num_rl-arvot eivät vastaa tranrf-arvoa
# The parts. $count: the pages.
diagnostics-check-pdb-structure = PDB:n rakenteellinen eheys
diagnostics-check-pdb-structure-ok = sentinel-b-puu, sivujen muodot, rivien ID:t ja kirjoitusosoittimet kunnossa
# $parts: what rekordbox left, joined with "; ".
diagnostics-check-pdb-structure-ok-bookkeeping = sentinel-b-puu, sivujen muodot, rivien ID:t ja kirjoitusosoittimet kunnossa; rekordboxin transaktiokirjanpito: { $parts }
# $parts: the problems, joined with "; ".
diagnostics-check-pdb-structure-fails = { $parts } — Korjaa USB korjaa tämän
# The parts. $count: what the part counts.
diagnostics-check-pdb-structure-stale-btree = { $count } sentinel-sivulla on vanhentunut B-puu
diagnostics-check-pdb-structure-ec-conflict = { $count } taulun kirjoitusosoitin on ristiriidassa
diagnostics-check-pdb-structure-truncated = { $count } taulun ilmoittama viimeinen sivu on tiedoston lopun ulkopuolella
diagnostics-check-pdb-structure-torn-pages = { $count ->
    [one] { $count } empty_candidate-sivu
   *[other] { $count } empty_candidate-sivua
} vaurioitunut keskeytyneessä kopioinnissa
diagnostics-check-pdb-structure-torn-tail = PDB-tiedoston loppuosa vaurioitunut keskeytyneessä kopioinnissa
diagnostics-check-pdb-playlists = PDB:n soittolistat
# $nodes: the playlist tree's rows. $entries: the playlists' tracks.
diagnostics-check-pdb-playlists-counts = { $nodes ->
    [one] { $nodes } puusolmu
   *[other] { $nodes } puusolmua
}, { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
}
diagnostics-check-pdb-history = PDB:n historia
# $playlists, $entries, $rows: the history tables' rows.
diagnostics-check-pdb-history-counts = { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
}, { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
}, { $rows ->
    [one] { $rows } rivi
   *[other] { $rows } riviä
}
# A history check's detail when the database has no history.
diagnostics-check-history-empty = tyhjä
diagnostics-check-num-rl-pages = num_rl=8191-sivut
# $count: the pages with the value. $total: all pages.
diagnostics-check-num-rl-pages-detail = { $count }/{ $total } sivua (käytetään nrs-arvoa varatietona)
diagnostics-check-nrs-wrapping = nrs-arvon ylivuoto
# $count: the pages.
diagnostics-check-nrs-wrapping-detail = { $count } sivulla rivimäärä ylittää otsakkeen nrs-arvon
diagnostics-check-orphaned-entries = Orvot merkinnät
# $entries: the playlist rows. $tracks: the missing track ids they point to.
diagnostics-check-orphaned-entries-detail = { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
} viittaa { $tracks } kappaletunnisteeseen, jota ei ole PDB:ssä
diagnostics-check-empty-duplicate-playlists = Tyhjät kaksoissoittolistat
# $count: empty PDB playlists named like a playlist with tracks.
diagnostics-check-empty-duplicate-playlists-detail = { $count ->
    [0] millään tyhjällä soittolistalla ei ole samannimistä soittolistaa, jossa on kappaleita
    [one] { $count } tyhjällä soittolistalla on samanniminen soittolista, jossa on kappaleita; Korjaa USB poistaa sen
   *[other] { $count } tyhjällä soittolistalla on samanniminen soittolista, jossa on kappaleita; Korjaa USB poistaa ne
  }
diagnostics-check-parse-warnings = Jäsennysvaroitukset
# $count: the warnings.
diagnostics-check-parse-warnings-detail = { $count ->
    [one] { $count } varoitus
   *[other] { $count } varoitusta
} jäsennyksen aikana

diagnostics-check-edb = eDB
diagnostics-check-edb-missing = Tiedostoa ei löytynyt
diagnostics-check-edb-opened = Avattiin onnistuneesti
diagnostics-check-edb-unable = Ei voi avata
diagnostics-check-pdb-paths = PDB:n indeksoidut polut
diagnostics-check-edb-paths = eDB:n indeksoidut polut
# $count: the track paths the database lists.
diagnostics-check-paths-count = { $count ->
    [one] { $count } kanoninen kappalepolku
   *[other] { $count } kanonista kappalepolkua
  }
diagnostics-check-path-agreement = PDB:n ja eDB:n polkujen yhtäpitävyys
diagnostics-check-path-agreement-agree = PDB:n ja eDB:n kanoniset polkujoukot täsmäävät
# The parts of a disagreement, joined with "; ". $count: the paths or tracks.
diagnostics-check-path-agreement-pdb-only = { $count ->
    [one] { $count } vain PDB:ssä oleva polku
   *[other] { $count } vain PDB:ssä olevaa polkua
  }
diagnostics-check-path-agreement-edb-only = { $count ->
    [one] { $count } vain eDB:ssä oleva polku
   *[other] { $count } vain eDB:ssä olevaa polkua
  }
# Of the paths above, the played tracks (in a history session, in no playlist) the
# history sync copies to the database without them.
diagnostics-check-path-agreement-played-tracks = Näistä { $count } on soitettuja kappaleita, jotka ”{ repair-fix-history-sync }” kopioi
diagnostics-check-pdb-analysis = PDB:n analyysiviittaukset
# $with: the track rows with an analysis path. $total: all track rows. $refs: the different analysis files they point to.
diagnostics-check-pdb-analysis-detail = { $with }/{ $total } kappalerivillä on analyysipolku; { $refs ->
    [one] { $refs } erillinen analyysitiedostoviittaus
   *[other] { $refs } erillistä analyysitiedostoviittausta
}
diagnostics-check-no-pdb-data = PDB-tietoja ei ole saatavilla
diagnostics-check-edb-analysis = eDB:n analyysiviittaukset
# $with: the content rows with an analysis path. $total: the playlists' content rows. $refs: the different analysis files they point to. $entries: the playlist rows.
diagnostics-check-edb-analysis-detail = { $with }/{ $total } soittolistaan liitetyllä sisältörivillä on analyysipolku; { $refs ->
    [one] { $refs } erillinen analyysitiedostoviittaus
   *[other] { $refs } erillistä analyysitiedostoviittausta
} { $entries } soittolistamerkinnästä
diagnostics-check-edb-analysis-no-tracks = eDB:ssä ei ole kappaleita
diagnostics-check-edb-analysis-no-data = eDB:n soittolistatietoja ei ole saatavilla
diagnostics-check-playlist-data = Soittolistatiedot
# Event Log line for a playlist only the eDB has. $playlist: its name. $count: its tracks.
diagnostics-warning-playlist-edb-only = { $playlist }: vain eDB:ssä ({ $count ->
    [one] { $count } merkintä
   *[other] { $count } merkintää
}), puuttuu PDB:stä
# Event Log lines for an empty playlist folder only one database has. $folder: its path.
diagnostics-warning-folder-pdb-only = { $folder }: tyhjä kansio vain PDB:ssä, puuttuu eDB:stä
diagnostics-warning-folder-edb-only = { $folder }: tyhjä kansio vain eDB:ssä, puuttuu PDB:stä
# The playlist table's matched column. $matched: playlist entries in both databases. $percent: their share of the larger side, such as 98.
diagnostics-matched-percent = { $matched } ({ $percent } %)
diagnostics-check-overall-resolution = Kappaleviittausten löytyminen
# $resolved: the playlist rows whose track exists. $total: all playlist rows. $percent: the share, such as 98.5. $playlists: the playlists.
diagnostics-check-overall-resolution-detail = { $resolved }/{ $total } merkinnän kappale löytyi ({ NUMBER($percent) } %) yhteensä { $playlists } soittolistalta
diagnostics-check-unresolved-playlists = Soittolistat, joiden kappaleita ei löydy
# $count: the playlists with entries whose track is missing.
diagnostics-check-unresolved-playlists-detail = { $count } soittolistassa on merkintöjä, joiden kappale puuttuu. Luettelo on tapahtumalokissa.
# Event Log line for a playlist with missing tracks. $playlist: its name. $resolved: its rows whose track exists. $total: its rows. $percent: the share, such as 98.5.
diagnostics-warning-playlist-unresolved = { $playlist }: { $resolved }/{ $total } merkinnän kappale löytyi ({ NUMBER($percent) } %)

# The player counter checks. t00, t08, t11, t12, t17, t18, t19, ec, nrs, num_rl, rowpf0 and
# tranrf0 are the PDB format's own names: keep them as they are.
diagnostics-check-history-page = PDB:n historiasivu
diagnostics-check-history-page-mismatch = t19 ei vastaa kappalemäärää eikä eDB:n ominaisuusriviä. Vanhemmat soittimet voivat näyttää kappalemääräksi 0 tai 1. Korjaus hoitaa tämän.
diagnostics-check-predicted-counter = Ennakoitu soitinlaskuri
# $playlists, $songs: what a player would count. $confidence: high, medium or low (not translated).
diagnostics-check-predicted-counter-detail = soittolistoja { $playlists }, kappaleita { $songs } (luottamus: { $confidence })
diagnostics-check-shape-mode = Muototila
# $mode: runtime, baseline-init or unknown (not translated). $baseline: diagnostics-check-yes or -no.
diagnostics-check-shape-mode-detail = { $mode } (baseline-init-tyyppinen: { $baseline })
diagnostics-check-yes = kyllä
diagnostics-check-no = ei
diagnostics-check-cross-check = Ristitarkistus
# $tracks: the PDB's track rows. $entries: its playlist rows.
diagnostics-check-cross-check-detail = t00-kappaleet { $tracks }, t08-tietueet { $entries }
diagnostics-check-history-pointers = Historiaosoittimet
diagnostics-check-primitive-signal = Primitiivinen signaali

diagnostics-check-edb-history = eDB:n historia
# $playlists, $entries: the eDB's history rows.
diagnostics-check-edb-history-counts = { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
}, { $entries ->
    [one] { $entries } merkintä
   *[other] { $entries } merkintää
}
diagnostics-check-string-alignment = Kappale- ja albumimerkkijonojen kohdistus
diagnostics-check-string-alignment-ok = Kaikki UTF-16- ja pitkät ASCII-merkkijonopaikat ovat 4 tavun kohdistuksessa
# $count: the rows. The repair_* names are commands: keep them.
diagnostics-check-string-alignment-misaligned = { $count } rivillä on kohdistamaton UTF-16- tai pitkä ASCII-merkkijono. Se voi jumittaa CDJ-soittimen tai aiheuttaa yhteysvirheen selattaessa. Korjaa USB korjaa tämän. Luettelo on tapahtumalokissa.
diagnostics-check-artist-layout = Artistinimen asettelu
diagnostics-check-artist-layout-ok = Kaikki esittäjänimet ovat siellä, minne rekordbox ne laittaa
# $count: the artist rows.
diagnostics-check-artist-layout-moved = { $count } artistirivillä nimi on eri kohdassa kuin rekordboxin kirjoittamana. PDB:n lukeva Engine DJ -soitin näyttää näiden artistien kappaleet ilman artistia. Korjaa USB korjaa tämän.
diagnostics-check-bpm-key = BPM:n ja sävellajin yhtäpitävyys
diagnostics-check-bpm-key-ok = PDB ja eDB ovat samaa mieltä BPM:stä ja sävellajista jokaisella kappaleella
# $count: the audio files.
diagnostics-check-bpm-key-mismatch = { $count } äänitiedoston PDB- ja eDB-riveillä on eri BPM tai sävellaji. CDJ-soittimet voivat näyttää eri arvon kuin sovellus. Korjaa USB yhtenäistää arvot ja ottaa BPM:n analyysitiedoston beatgridistä. Luettelo on tapahtumalokissa.
diagnostics-check-shared-analysis = Jaetut analyysitiedostot
diagnostics-check-shared-analysis-ok = jokaisella kappaleella on oma analyysitiedostonsa
# $tracks: the tracks. $files: the analysis files they share.
diagnostics-check-shared-analysis-shared = { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
} käyttää yhteensä { $files ->
    [one] { $files } analyysitiedosto
   *[other] { $files } analyysitiedostoa
}, joten soittimet voivat näyttää toisen kappaleen aaltomuodon ja beatgridin. Korjaa USB korjaa tämän. Luettelo on tapahtumalokissa.
# The Engine DJ library's checks.
diagnostics-check-engine-missing = Ei tällä USB-tikulla
diagnostics-check-engine-missing-detail = Tarvitaan vain Denon Prime- ja Numark Mixstream -soittimille. Kytke tälle USB-tikulle "Engine DJ -kirjasto" ennen kuin käytät sitä sellaisella; muuten soitin tuo PDB:n itse ja analysoi jokaisen kappaleen uudelleen
diagnostics-check-engine-upkeep = Pidetty ajan tasalla
diagnostics-check-engine-upkeep-on = Rakennetaan uudelleen aina, kun tämä sovellus muuttaa USB:tä
diagnostics-check-engine-upkeep-off = Pois tältä USB-tikulta: tämä sovellus jättää sen Engine DJ -kirjaston ennalleen, joten sen muutokset eivät tavoita Denon Prime- ja Numark Mixstream -soittimia
diagnostics-check-engine-sync = Vastaa PDB:tä
# $pdb: the PDB's write counter.
diagnostics-check-engine-sync-ok = Kirjoitettu PDB:lle #{ $pdb }
diagnostics-check-engine-sync-no-pdb = Kirjoitettu ilman PDB:tä: USB-tikulla ei ole sellaista, jonka soitin voisi tuoda
diagnostics-check-engine-not-written = Ei vielä kirjoitettu: luodaan seuraavan tikulle kopioinnin yhteydessä
# $library: the counter the library was written for. $pdb: the PDB's. Either can be "?".
diagnostics-check-engine-sync-behind = Kirjoitettu PDB:lle #{ $library }, USB-tikulla on #{ $pdb }. Soitin saattaa tuoda PDB:n uudelleen ja analysoida kappaleet itse. Kirjasto päivitetään seuraavan tikulle kopioinnin yhteydessä.
diagnostics-check-engine-version-ok = Kirjoitettu: { $players }
diagnostics-check-engine-version-other = Kirjoitettu: { $written }, mutta tikun asetus on { $wanted }. Seuraava tikulle kopiointi kirjoittaa sen uudelleen
# The USB drive's partition layout and filesystem, compared with one MBR partition with FAT32 (or HFS+).
diagnostics-check-drive-layout = Osiointi
# $fs: FAT32 or HFS+.
diagnostics-check-drive-layout-ok = Yksi MBR-osio, jonka tiedostojärjestelmä on { $fs }, kuten soittimet odottavat
# After the problems below: what to do about them.
diagnostics-check-drive-layout-reformat = Jotta jokainen soitin varmasti lukee tämän, varmuuskopioi USB, alusta se yhdellä MBR-osiolla ja FAT32:lla (ohjeet sovelluksen dokumentaation kohdassa USB-muistitikun valmistelu) ja kopioi kaikki takaisin.
# $version: FAT16 or FAT12.
diagnostics-drive-older-fat = Tiedostojärjestelmä on { $version }, ei FAT32.
diagnostics-drive-exfat = Tiedostojärjestelmä on exFAT, jota vain uudemmat soittimet lukevat.
# $name: the filesystem's name as the computer reports it, such as ntfs or apfs.
diagnostics-drive-other-fs = Tiedostojärjestelmä on { $name }, jota useimmat soittimet eivät osaa lukea.
diagnostics-drive-gpt = Osiotaulu on GPT, jota kaikki soittimet eivät osaa lukea.
diagnostics-drive-no-table = Asemalla ei ole osiotaulua: tiedostojärjestelmä kattaa koko aseman.
# $name: the partition table's type as the computer reports it.
diagnostics-drive-other-table = Osiotaulu on { $name }, ei MBR.
# $number: which partition of the drive this USB is.
diagnostics-drive-not-first = Tämä on aseman osio { $number }; soittimet lukevat vain ensimmäistä.
# $count: the drive's partitions, always more than one.
diagnostics-drive-more-partitions = Asemalla on { $count } osiota; soittimet lukevat vain ensimmäistä.
# $filesystem, $partition: sizes, such as 7.5 GB.
diagnostics-drive-fs-smaller = Tiedostojärjestelmän koko on { $filesystem }, mutta osion koko on { $partition }.

diagnostics-check-parity-identity = Soittolistatunnisteiden vastaavuus
# $count: the playlists.
diagnostics-check-parity-identity-detail = { $count } soittolistan tunniste eroaa PDB:n ja eDB:n välillä tai sitä ei löydy
diagnostics-check-parity-membership = Soittolistojen sisällön vastaavuus
# $pdb: the playlist tracks only the PDB has. $edb: those only the eDB has.
diagnostics-check-parity-membership-detail = sisältöerot: vain PDB:ssä={ $pdb }, vain eDB:ssä={ $edb }
diagnostics-check-parity-folders = Soittolistakansioiden yhtäpitävyys
# $count: the empty folders that only one of the PDB and the eDB has.
diagnostics-check-parity-folders-detail = { $count ->
    [0] mikään tyhjä kansio ei ole vain PDB:ssä tai vain eDB:ssä
    [one] { $count } tyhjä kansio vain PDB:ssä tai vain eDB:ssä
   *[other] { $count } tyhjää kansiota vain PDB:ssä tai vain eDB:ssä
  }
diagnostics-check-parity-ordering = Soittolistojen järjestyksen yhtäpitävyys
# $entries: the playlists whose tracks are in a different order. $playlists: those sorted differently.
diagnostics-check-parity-ordering-detail = merkintäjärjestyksen erot={ $entries }, soittolistan lajittelujärjestyksen erot={ $playlists }
diagnostics-check-parity-duplicates = PDB:n kaksoismerkinnät
# $count: the duplicate playlist rows.
diagnostics-check-parity-duplicates-detail = Löytyi { $count ->
    [one] { $count } ylimääräinen PDB-soittolistamerkintä
   *[other] { $count } ylimääräistä PDB-soittolistamerkintää
}
diagnostics-check-parity-pdb-metadata = PDB:n metatietojen täydellisyys
# $count: the tracks.
diagnostics-check-parity-pdb-metadata-detail = { $count } soittolistalla olevalta PDB-kappaleelta puuttuu soittimen tarvitsemia metatietoja
diagnostics-check-parity-paths = Ääni- ja analyysitiedostojen polkujen vastaavuus
# $count: the tracks.
diagnostics-check-parity-paths-detail = { $count } soittolistalla olevan kappaleen ääni- tai analyysitiedoston polut eroavat
diagnostics-check-parity-artwork = Kansikuvien yhtäpitävyys
# $count: the tracks.
diagnostics-check-parity-artwork-detail = { $count } soittolistalla olevan kappaleen kansikuva on vain toisessa tietokannassa
diagnostics-check-parity-dictionary = PDB:n hakemistotunnisteiden löytyminen
# $count: the tracks.
diagnostics-check-parity-dictionary-detail = { $count } soittolistalla olevan kappaleen pakollista PDB-hakemistotunnistetta ei löydy
diagnostics-check-parity-edb-metadata = eDB:n lähdetietojen täydellisyys
# $count: the tracks.
diagnostics-check-parity-edb-metadata-detail = { $count } soittolistalla olevalta eDB-kappaleelta puuttuu tietokantojen täsmällisessä vertailussa tarvittavia metatietoja
diagnostics-check-parity-rating-colour = Arvion ja värin vastaavuus
# $count: the tracks. $ratings, $colours: those whose rating or colour differs.
diagnostics-check-parity-rating-colour-detail = { $count } soittolistalla olevan kappaleen arvio tai väri eroaa PDB:n ja eDB:n välillä (arvio eroaa: { $ratings }, väri eroaa: { $colours })

# The progress bar while the job runs; its first steps are usb-progress-resolving-root,
# usb-progress-parsing-pdb and usb-progress-reading-edb.
diagnostics-progress-checking-pdb-integrity = USB: Tarkistetaan PDB:n eheyttä
diagnostics-progress-checking-database-access = USB: Tarkistetaan tietokantojen käytettävyyttä
diagnostics-progress-checking-contents-integrity = USB: Tarkistetaan sisällön eheyttä (vain tietokannat)
diagnostics-progress-checking-analysis-references = USB: Tarkistetaan analyysiviittauksia
diagnostics-progress-comparing-playlist-sources = USB: Verrataan soittolistalähteitä

diagnostics-warning-unindexed-audio = indeksoimaton äänitiedosto: { $path }
diagnostics-warning-shared-analysis = jaettu analyysitiedosto: { $path }, käyttää { $tracks }
# $path: the track's USB path.
diagnostics-warning-bpm-key-mismatch = BPM/sävellaji eroaa PDB:n ja eDB:n välillä: { $path }
# $row: the PDB row, such as "track #12 (title)".
diagnostics-warning-string-misalignment = kohdistamaton merkkijonopaikka: { $row }
# Event Log warnings for the stick's analysis folder. $path: the file or folder.
diagnostics-warning-anlz-malformed = virheellinen analyysimerkintä: { $path }
diagnostics-warning-anlz-malformed-empty = virheellinen analyysimerkintä on tyhjä: { $path }
diagnostics-warning-anlz-empty = analyysitiedosto vaikuttaa tyhjältä: { $path }
# $error: the reason, from the OS.
diagnostics-warning-anlz-unreadable = analyysitiedoston { $path } metatietoja ei voitu lukea: { $error }
diagnostics-warning-anlz-walk-failed = USBANLZ-analyysikansion läpikäynti epäonnistui: { $error }

## repair

# The status line when Repair USB waits for the name of the playlist it adds.
repair-name-needed-status = Korjaa USB tarvitsee nimen soittolistalle, johon listaamattomat äänitiedostot lisätään.
# Check files' section under Technical details: each fix Repair USB would run.
repair-check-group = Ääni- ja analyysitiedostot
repair-check-section = Mitä Korjaa USB korjaa
repair-check-nothing-found = Ei löytynyt mitään
repair-check-nothing-found-detail = Korjaa USB -toiminnolla ei ole tällä tikulla korjattavaa.
# The status line after applying fixes. $applied, $failed: the fixes. $ms: how long it took.
repair-apply-complete = Korjaus valmis: { $applied } tehty, { $failed } epäonnistunut ({ $ms } ms)
# The same, when diagnostics ran again after the fixes.
repair-apply-complete-refreshed = Korjaus valmis: { $applied } tehty, { $failed } epäonnistunut ({ $ms } ms). Tarkistus päivitetty.

# Repair USB's fixes: each fix's title, then what it does. The words in code style
# (DAT, EXT, 2EX, ANLZ, PPTH, PVBR, PVB2, tt=…, u5, num_rl, nrs, empty_candidate,
# next_unused_page, seqdb, playlist_entries, history_content) are file-format names: keep them.
repair-fix-empty-analysis = Korjaa tyhjät analyysitiedostot
repair-fix-empty-analysis-description = Luo puuttuvat tai tyhjät DAT/EXT/2EX-niput uudelleen, kun lähdeääni on löydettävissä.
repair-fix-bpm-key = Korjaa BPM:n ja sävellajin ristiriita
repair-fix-bpm-key-description = Asettaa kappaleen kaikille PDB- ja eDB-riveille uusimman version BPM:n ja sävellajin, jotta kaikki soittimet näyttävät samat arvot. BPM otetaan analyysitiedoston beatgridistä ja sävellaji uusimmalta riviltä. Jos tikulle on kopioitu useasta rekordbox-kirjastosta, samalla tiedostolla voi olla rivi jokaista kirjastoa kohti. Uusimmaksi valitaan eDB:n viimeisin rivi tai sen puuttuessa PDB:n viimeisin rivi. Analyysitiedostoja ei muuteta. Kappaleet on lueteltu tapahtumalokissa.
repair-fix-app-analysis = Päivitä analyysitiedostot tästä sovelluksesta
# $count: the tracks.
repair-fix-app-analysis-description = Kappaleita, joiden sovelluksen vanhemmalla versiolla kirjoitetut analyysitiedostot ovat vanhentuneet: { $count }. Jokaiselle täydennetään puuttuvat osat: kirjaston aaltomuoto karkean tai venyneen tilalle, oma analyysitiedosto yhteisen tilalle, soittimien käyttämä kappalepolku (PPTH), beatgrid rekordboxin muodossa ja MP3-hakuhakemisto (PVBR). Jos kappale ei ole kirjastossa, aaltomuoto piirretään sen äänestä. Kirjaston kappale analysoidaan ensin, jos aaltomuoto vielä puuttuu. BPM, iskut, cue-pisteet ja soittimien kirjoittamat tiedot säilyvät. rekordboxin omia analyysitiedostoja ei muuteta. Luettelo on tapahtumalokissa.
repair-fix-flac-seek = Lisää puuttuvat FLAC-hakutiedot
repair-fix-flac-seek-description = Lukee jokaisen USB-tikun FLAC-tiedoston ja kirjoittaa hakuhakemiston (PVB2 .EXT-tiedostoon). Pitkillä kappaleilla noin 98 % merkinnöistä vastaa rekordboxin omia; loput ovat yhden kehyksen myöhemmin. Beatgridit, cue-pisteet ja aaltomuodot säilyvät. Tiedostot, jotka eivät jäsenny puhtaasti, ohitetaan ja nimetään tapahtumalokissa.
repair-fix-ec-conflict = Korjaa taulun kirjoitusosoittimen ristiriita
# $count: the tables.
repair-fix-ec-conflict-description = Taulut, joiden empty_candidate-osoitin osoittaa sivulle, jonka toinen taulu on jo ottanut datakäyttöön: { $count }. DJ-ohjelmisto validoi tämän invariantin ja ilmoittaa "database corrupted", kun se löytää ristiriidan. Korjaus siirtää jokaisen ristiriitaisen empty_candidate-arvon vapaalle sivulle fyysisen tiedoston ulkopuolelle ja päivittää otsakkeen next_unused_page-arvon.
repair-fix-truncated = Korjaa katkaistu tauluketju
# $count: the tables.
repair-fix-truncated-description = Taulut, jotka ilmoittavat viimeisen sivun, jota ei fyysisesti ole tiedostossa: { $count } (lisäävä kirjoitus keskeytyi, kun tauluosoitinta oli jo siirretty mutta uusia sivuja ei ollut kirjoitettu levylle). Korjaus osoittaa taulun last/empty_candidate-kentät takaisin todelliselle viimeksi kirjoitetulle sivulle; sivujen sisältöön ei kosketa. Tämä on rakenteellinen edellytys ja ajetaan aina ennen muita korjauksia, myös tiukan vastaavuuden päivitystä.
repair-fix-torn-growth = Korjaa keskeytyneen kopioinnin vaurioittamat kasvusivut
# $count: the pages. The second form is for a file also left longer than its pages.
repair-fix-torn-growth-description = Tikulle kopiointi keskeytyi esimerkiksi USB-tikun irrotuksen vuoksi, kun rekordbox kasvatti PDB:tä. Seuraavaa kirjoitusta varten varatut empty_candidate-sivut ({ $count }) eivät saaneet dataa. Niille jäi virheellistä sisältöä, vaikka uudelleenkäyttö vaatii tyhjän sivun. Korjaus nollaa nämä sivut ja laskee seqdb:n uudelleen. Tauluketjut, sivuhakemisto ja transaktiohistoria säilyvät. Tämä rakenteellinen korjaus tehdään aina ennen muita korjauksia ja tietokantojen yhtenäistämistä. Yhtenäistäminen voi kasvattaa tiedostoa, jolloin loppuosan katkaisuraja vanhenisi ja myöhempi katkaisu poistaisi juuri kirjoitettuja kappaleita ja soittolistoja.
repair-fix-torn-growth-description-tail = Tikulle kopiointi keskeytyi esimerkiksi USB-tikun irrotuksen vuoksi, kun rekordbox kasvatti PDB:tä. Seuraavaa kirjoitusta varten varatut empty_candidate-sivut ({ $count }) eivät saaneet dataa. Niille jäi virheellistä sisältöä tyhjän sivun sijaan, ja tiedosto jatkuu next_unused_page-arvon yli täyttämättömänä. Korjaus nollaa nämä sivut, katkaisee täyttämättömän loppuosan ja laskee seqdb:n uudelleen. Tauluketjut, sivuhakemisto ja transaktiohistoria säilyvät. Tämä rakenteellinen korjaus tehdään aina ennen muita korjauksia ja tietokantojen yhtenäistämistä. Yhtenäistäminen voi kasvattaa tiedostoa, jolloin loppuosan katkaisuraja vanhenisi ja myöhempi katkaisu poistaisi juuri kirjoitettuja kappaleita ja soittolistoja.
repair-fix-t19 = Aktivoi PDB:n historiasivu
repair-fix-t19-description = tt=19-sivulla on edelleen käyttämättömän USB-tikun yksi suljettu rivi tai vanhemman sovellusversion kirjoittamat kaksi kiinteää riviä. Vaihtoehtoisesti tikun nimi puuttuu sivulta, vaikka tikulla on nimi. Siksi vanhemmat soittimet näyttävät kappalemääräksi 0 tai 1. Kirjoittaa sivun rekordboxin käyttämäksi rengasrakenteeksi, jossa on rivi jokaista kappaletta kohti ja tikun nimi. Mallirivi säilyy, ja sivu merkitään aktiiviseksi. Muita sivuja ei muuteta.
repair-fix-string-alignment = Korjaa merkkijonojen kohdistus
# $count: the track and album rows.
repair-fix-string-alignment-description = Kirjoittaa uudelleen { $count } kappale- tai albumiriviä, joiden UTF-16- tai pitkä ASCII-merkkijono (nimi, tiedostonimi, kommentti, albumin nimi jne.) ei ala neljän tavun rajalta. MIPS-pohjaiset CDJ-soittimet vaativat tämän kohdistuksen nelitavuista merkkijono-otsaketta luettaessa. Väärä kohdistus jumittaa soittimen tai aiheuttaa yhteysvirheen selattaessa tai heti kappaleluetteloa avattaessa.
repair-fix-artist-layout = Korjaa artistinimen asettelu
# $count: the artist rows.
repair-fix-artist-layout-description = Kirjoittaa { $count ->
    [one] { $count } artistirivi
   *[other] { $count } artistiriviä
} uudelleen rekordboxin käyttämään muotoon: tavallinen ASCII-nimi kohtaan 10 ja UTF-16-nimi neljän tavun rajalle kohtaan 12. Sovelluksen vanhemmat versiot kirjoittivat kaikki artistinimet kohtaan 12, jolloin Engine DJ -soittimen oma PDB-tuonti tulkitsee artistin puuttuvan.
repair-fix-header = Korjaa PDB-otsakkeen yhteensopivuuskenttä
# $current: the value in the file. $target: the value the repair writes.
repair-fix-header-description = Paikkaa vain tavut 0x10..0x14 arvosta { $current } sisäänrakennettuun yhteensopivuusarvoon { $target }.
repair-fix-duplicate-copies = Poista ylimääräiset äänitiedostokopiot
# $count: the copies.
repair-fix-duplicate-copies-description = Äänitiedostot USB-tikulla, jotka eivät ole millään soittolistalla ja ovat tavu tavulta kopio saman kansion kappaleesta: { $count }. Poistaa jokaisen kopion; alkuperäinen kappale säilyttää soittolistansa, cue-pisteensä ja analyysinsä. Tiedostoluettelo on tapahtumalokissa.
repair-fix-unindexed = Lisää listaamattomat äänitiedostot soittolistalle
# $count: the files.
repair-fix-unindexed-description = Äänitiedostot USB-tikulla, jotka eivät ole millään soittolistalla (esim. kun tietokannat on palautettu varmuuskopiosta): { $count }. Lisää jokaisen alla nimettyyn USB-soittolistaan ja käyttää uudelleen niiden analyysitiedostoja; mitään ei kopioida eikä poisteta. Tiedostoluettelo on tapahtumalokissa.
# The name dialog's starting value: the playlist's name on the USB. Re-running the fix with the same name adds to that playlist.
repair-fix-unindexed-default-name = Listaamattomat
repair-fix-relink = Yhdistä siirretyt äänitiedostot uudelleen
# $count: the tracks.
repair-fix-relink-description = Kappaleet, jotka osoittavat puuttuvaan tiedostoon, vaikka sama kappale on USB-tikulla toisella nimellä tai toisessa kansiossa: { $count }. Osoittaa jokaisen löydettyyn tiedostoon; se säilyttää soittolistansa, cue-pisteensä ja analyysinsä. Luettelo on tapahtumalokissa.
repair-fix-missing-audio = Poista viittaukset puuttuviin äänitiedostoihin
# $count: the files.
repair-fix-missing-audio-description = Äänitiedostot, joita ei enää ole USB-tikulla: { $count }. Poistaa niiden kappaleet molemmista tietokannoista (kappale- ja sisältörivit, soittolistamerkinnät). Historia-soittolistalla olevat kappaleet säilyvät. Tiedostoluettelo on tapahtumalokissa.
repair-fix-stray-tracks = Poista kappaleet, jotka eivät ole millään soittolistalla
repair-fix-stray-tracks-description = Kappaleet, joita tietokanta listaa mutta joita mikään sen omista soittolistoista tai soittohistorioista ei sisällä. Kumpikin tietokanta tarkistetaan erikseen. Tietokantaa selaavat soittimet näyttävät kappaleen, jota ei ole millään soittolistalla, ja jos toisessa tietokannassa ei ole riviä samalle tiedostolle, sitä lukevat soittimet eivät näytä kappaletta lainkaan. Poistaa nämä rivit (ja vain niiden käyttämät kansikuvat) siitä tietokannasta, jossa ne ovat. Ääni- ja analyysitiedostot jäävät USB-tikulle. Kappaleet näkyvät tapahtumalokissa.
repair-fix-history-sync = Synkronoi soittohistoria tietokantojen välillä
# $pdb: the sessions the PDB gets. $edb: the sessions the eDB gets. $tracks: played tracks copied first.
repair-fix-history-sync-description = Vain toisessa tietokannassa olevat tai tietokantojen välillä eroavat soittokerrat: { $pdb } PDB:hen, { $edb } eDB:hen. Soitetut kappaleet, jotka ovat vain toisessa tietokannassa eivätkä millään soittolistalla ({ $tracks }), kopioidaan ensin toiseen tietokantaan soittolistakappaleiden tavoin, jotta ne eivät jää historiasta pois. Soittokerran historia kirjoitetaan toiseen tietokantaan USB-tikun historia -sivun mukaisesti: käytetään PDB:n tietoja, jos siinä on kappaleita, muuten eDB:n. Kappaleet yhdistetään tiedostopolun perusteella, ei tietokantojen erikseen antamilla numeroilla. Myös soittimen PDB-kappalenumeroilla kirjoittama eDB-historia korjataan PDB:n tietojen pohjalta. PDB:hen lisättävä historia kirjoitetaan uusille sivuille samalla tavalla kuin soitin sen kirjoittaa.
repair-fix-strict-parity = Yhtenäistä USB-tikun tietokannat
# $summary: repair-strict-parity-summary, what a dry run would change.
repair-fix-strict-parity-description = Kerää toisistaan eroavat soittolistat eDB:stä ja PDB:stä, yhdistää molempien metatiedot ja kirjoittaa tietokannat kerran samoilla kirjoitustoiminnoilla kuin tikulle kopioitaessa. { $summary }.
# $error: why the dry run failed, in English.
repair-fix-strict-parity-description-failed = Kerää toisistaan eroavat soittolistat eDB:stä ja PDB:stä, yhdistää molempien metatiedot ja kirjoittaa tietokannat kerran samoilla kirjoitustoiminnoilla kuin tikulle kopioitaessa. Koeajo epäonnistui: { $error }.
repair-fix-strict-parity-pdb-missing = Tällä USB-tikulla on eDB mutta ei PDB:tä, joten vanhemmat soittimet eivät näytä musiikkia. Luo PDB:n samalla tavalla kuin USB-tikun valmistelu ja kirjoittaa siihen kaikki eDB:n soittolistat.
repair-fix-strict-parity-edb-missing = Tällä USB-tikulla on PDB mutta ei eDB:tä, joten uudemmat soittimet ja rekordbox eivät näytä musiikkia. Luo eDB:n samalla tavalla kuin USB-tikun valmistelu ja kirjoittaa siihen kaikki PDB:n soittolistat.
# What the strict-parity upgrade changes. $playlists: the playlists merged. $edbadded, $edbchanged: eDB rows. $tracks, $trackschanged: PDB tracks. $pdbplaylists: PDB playlists added. $duplicates: duplicate entries removed.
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
# The same, when played tracks only one database had (in a history session, in no
# playlist of its own) were copied to the other. $count: tracks; $summary: the line above.
repair-strict-parity-played-tracks = kopioitu { $count ->
    [one] { $count } soitettu kappale
   *[other] { $count } soitettua kappaletta
} tietokantaan, josta ne puuttuivat; { $summary }
# The same, when the other database's play history was copied after the write (to a
# rebuilt database, or after copying played tracks). $count: sessions copied; $summary: the line above.
repair-strict-parity-history-synced = kopioitu { $count } soittokerran historia; { $summary }
# The same, when one database was missing. $summary: the line above.
repair-strict-parity-rebuilt-pdb = puuttuva PDB rakennettu eDB:stä; { $summary }
repair-strict-parity-rebuilt-edb = puuttuva eDB rakennettu PDB:stä; { $summary }
# The same, when the eDB had top-level copies of playlists that sit in folders
# (an earlier version's repair flattened them). $count: copies removed;
# $summary: the line above.
repair-strict-parity-flattened-copies = poistettu { $count ->
    [one] { $count } ylimääräinen eDB-soittolistamerkintä
   *[other] { $count } ylimääräistä eDB-soittolistamerkintää
} ylimmältä tasolta; vastaavat soittolistat ovat kansioissa; { $summary }
# The same, when empty folders only one database had were added to the other. $count: the
# folders; $summary: the line above.
repair-strict-parity-folders-added = lisätty vain toisessa tietokannassa olleita tyhjiä kansioita: { $count }; { $summary }
# The same, when playlists of one folder whose names differ only in case or punctuation were
# merged into the first of them. $count: playlist rows removed (both databases); $summary: the line above.
repair-strict-parity-same-name-merged = yhdistetty samannimiset soittolistat samassa kansiossa ({ $count ->
    [one] { $count } soittolista poistettu
   *[other] { $count } soittolistaa poistettu
}); { $summary }
repair-fix-empty-duplicate-playlists = Poista tyhjät kaksoissoittolistat
# $count: the empty playlists.
repair-fix-empty-duplicate-playlists-description = { $count } tyhjällä PDB-soittolistalla on sama nimi kuin saman kansion kappaleita sisältävällä soittolistalla. Poistaa tyhjät kopiot PDB:stä ja myös eDB:stä, jos ne ovat siellä. Kappaleita sisältävät soittolistat säilyvät. Suoritetaan aina ennen tietokantojen yhtenäistämistä, joka yhdistää soittolistat nimen perusteella.

# The rows for what the repair can't fix: the problem, then what to do.
# $count: the entries.
repair-unsupported-malformed-analysis = { $count ->
    [one] { $count } viallinen USBANLZ-merkintä
   *[other] { $count } viallista USBANLZ-merkintää
  }
repair-unsupported-malformed-analysis-reason = Nämä viittaavat USB-tikun analyysikansion vaurioihin tai ylimääräisiin tiedostoihin. Tarkista tapahtumalokin ”virheellinen analyysimerkintä” -merkinnät ja kopioi kyseiset kappaleet tikulle uudelleen tai luo tikun analyysitiedot uudelleen.
# The USB drive's partitions or filesystem differ from one MBR partition with FAT32; its reason is diagnostics-check-drive-layout-reformat.
repair-unsupported-drive-layout = USB-asema on osioitu tai alustettu tavalla, jota kaikki soittimet eivät lue
# $count: the tracks. $format: MP3 or FLAC.
repair-unsupported-seek-data = { $count } kappaleelta muodossa { $format } puuttuvat hakutiedot, eikä niitä voi lisätä
repair-unsupported-seek-data-reason = Hakuhakemistoa ei voi rakentaa näistä tiedostoista (tapahtumaloki nimeää jokaisen ja syyn). Vioittunut tiedosto tarvitsee ehjän kopion.
# $count: the files.
repair-unsupported-no-audio = { $count ->
    [one] { $count } luetteloitu äänitiedosto
   *[other] { $count } luetteloitua äänitiedostoa
} puuttuu: USB-tikun Contents-kansiossa ei ole ääntä
repair-unsupported-no-audio-reason = Näyttää tietokantojen kopiolta ilman musiikkia. Kopioi äänitiedostot takaisin sen sijaan, että poistaisit jokaisen kappaleen.
# $count: the tracks.
repair-unsupported-history-audio = { $count } historian kappaleelta puuttuu äänitiedosto
repair-unsupported-history-audio-reason = Historia-soittolistalla olevia kappaleita ei poisteta. Kopioi tiedostot takaisin USB-tikulle (tapahtumaloki luettelee ne).

# The fix rekordbox's bookkeeping needs, run with every repair and never listed: its title shows
# in the apply progress. Its description is for the CLI tool only and stays English.
repair-fix-stale-btree = Korjaa vanhentunut sentinel-B-puu-indeksi
repair-fix-footer-transaction = Korjaa PDB-sivujen alatunnisteet
# $count: the pages.
repair-fix-footer-transaction-description = Kirjoittaa { $count } PDB-datasivun u5/num_rl-alatunnistekentät uudelleen sivun omien tranrf-bittien perusteella rekordboxin käyttämään muotoon. Sovelluksen vanhemmat versiot muuttivat niitä, mikä saa rekordbox 6:n kaatumaan tai menettämään soittolistoja seuraavan tikulle kopioinnin yhteydessä.
repair-fix-page-headers = Korjaa vaurioituneet PDB-sivuotsakkeet
# $count: the pages.
repair-fix-page-headers-description = Palauttaa { $count } PDB-datasivun liput ja käytössä olevien rivien määrän sivun rivialatunnisteesta. rekordbox jättää tällaisia sivuja kaatuessaan tikulle kopioinnin aikana.
repair-fix-damaged-tracks = Yhdistä vaurioituneet kappalerivit
# $count: the track rows.
repair-fix-damaged-tracks-description = { $count } kappalerivin tiedostonimi on ylikirjoittunut rekordboxin kaaduttua kirjoittamisen aikana. Samasta musiikkitiedostosta on myös ehjä rivi. Säilyttää soittohistoriassa olevan rivin tai muuten aiemman rivin, siirtää toisen rivin soittolista- ja historiamerkinnät siihen ja poistaa toisen rivin molemmista tietokannoista.
repair-fix-rebuild-damaged-tracks = Rakenna vaurioituneet kappalerivit uudelleen
# $count: the track rows.
repair-fix-rebuild-damaged-tracks-description = { $count } kappalerivin tiedostonimi, kappaleen nimi tai muu teksti on ylikirjoittunut rekordboxin kaaduttua kirjoittamisen aikana. Samasta musiikkitiedostosta ei ole ehjää riviä. Palauttaa tekstit USB-tikun musiikkitiedostosta, joka tunnistetaan koon ja säilyneiden merkkien perusteella. Soittolista- ja historiamerkinnät säilyvät. Jos musiikkitiedostoa ei löydy, rivi poistetaan. Soittohistoriassa oleva rivi kuitenkin säilytetään ja vain vaurioituneet merkit poistetaan.
repair-fix-damaged-playlists = Korjaa vaurioituneet soittolistat
# $count: the playlist rows.
repair-fix-damaged-playlists-description = { $count ->
    [one] { $count } soittolistarivi
   *[other] { $count } soittolistariviä
} on vaurioitunut rekordboxin kaaduttua kirjoittamisen aikana. Palauttaa nimet eDB:stä, varmuuskopiosta tai rekordboxin PDB:hen jättämistä vanhoista kopioista. Poistaa puoliksi kirjoitetun soittolistan, joka sai toisen soittolistan tunnisteen. Korjaus lisää sen takaisin eDB:stä, jos se löytyy sieltä.

# The progress bar's detail, next to the elapsed time: counts, sizes and read speed of the step
# its message names. $done, $total: items done and in all.
progress-detail-count = { $done }/{ $total }
# $speed: megabytes per second, e.g. "0.12" or "2.6".
progress-detail-count-speed = { $done }/{ $total } · { $speed } MB/s
# $index, $count: which playlist of several being exported.
progress-detail-count-playlist = { $done }/{ $total } · soittolista { $index }/{ $count }
progress-detail-count-playlist-speed = { $done }/{ $total } · soittolista { $index }/{ $count } · { $speed } MB/s
# $done, $total: megabytes copied and the file's size, e.g. "1.2" and "1.9".
progress-detail-bytes = { $done }/{ $total } MB
progress-detail-bytes-speed = { $done }/{ $total } MB · { $speed } MB/s

# The progress bar while repairing.
repair-progress-baseline = USB: Tarkistetaan tietokannat
repair-progress-collect = USB: Tarkistetaan ääni- ja analyysitiedostot
repair-progress-apply = USB: Korjataan
repair-progress-backup = USB: Varmuuskopioidaan tietokannat ennen korjausta
# $file: the database being copied: PDB or eDB.
repair-progress-backup-file = USB: Varmuuskopioidaan tietokannat ennen korjausta — { $file }
repair-progress-open = USB: Avataan korjauksen tietokannat
repair-progress-save = USB: Tallennetaan korjatut tietokannat
repair-progress-applied = USB: Korjaukset tehty
repair-progress-name-needed = USB: Odotetaan soittolistan nimeä
# $fix: the fix's title (repair-fix-…), here and below.
repair-progress-applying = USB: Tehdään korjausta { $fix }
repair-progress-finished = USB: Valmis { $fix }
# The fix reading a music file in full. $file: its name.
repair-progress-applying-file = USB: Tehdään korjausta { $fix } — { $file }

# Event Log warnings from Repair USB, the details its rows link to. $path: a file on
# the stick, here and below.
# $values: the BPM and key the track gets and what each row holds ("set to 128.00 / 8A (BPM
# from the analysis grid), PDB #12 127.00 / 8A, eDB #40 128.00 / 1A"): data, not translated.
repair-warning-bpm-key-mismatch = BPM/sävellaji eroaa: { $path } ({ $values })
# $tracks: the track files that name it, comma-separated. $owner: the one that keeps it.
repair-warning-shared-analysis = yhteinen analyysitiedosto: { $path }, käyttäjät { $tracks }; säilytetään kappaleella { $owner }
repair-warning-shared-analysis-no-owner = yhteinen analyysitiedosto: { $path }, käyttäjät { $tracks }; ei säilytetä millään kappaleella (jokainen saa oman)
# $format: MP3 or FLAC. $reason: what in the audio file stops it (technical, not translated).
repair-warning-seek-data-unfixable-replace = { $format }-hakuhakemistoa ei voi lisätä ({ $reason }; korvaa se ehjällä kopiolla): { $path }
repair-warning-seek-data-unfixable-report = { $format }-hakuhakemistoa ei voi lisätä ({ $reason }; ilmoita tästä tiedostosta (muototiedot, ei ääntä), jotta sen hakuhakemistoa voidaan tukea): { $path }
repair-warning-missing-audio-scan-skipped = puuttuvan äänen haku ohitettu: Contents-hakemisto puuttuu tai on tyhjä (vain tietokannat -tilannekuva)
repair-warning-history-audio-missing = historian kappaleen äänitiedosto puuttuu: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track = rekordboxin kaatuminen vaurioitti kappaleriviä eikä ehjää yhdistettävää riviä löytynyt: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track-removed = rekordboxin kaatuminen vaurioitti kappaleriviä eikä musiikkitiedostoa löytynyt; rivi poistettiin: { $path }
# $path: the damaged path, as the databases hold it.
repair-warning-damaged-track-kept = rekordboxin kaatuminen vaurioitti kappaleriviä eikä musiikkitiedostoa löytynyt; rivi säilytettiin soittohistorian vuoksi ja vaurioituneet merkit poistettiin: { $path }
# $original: the indexed file it copies.
repair-warning-duplicate-audio = ylimääräinen äänitiedostokopio: { $path } (kopio tiedostosta { $original })
# $old: where the databases point. $new: where the file is now.
repair-warning-moved-audio = siirretty ääni: { $old } -> { $new }
repair-warning-missing-audio = puuttuvan äänen viittaus: { $path }
# $path: the track's audio file, as the database holds it.
repair-warning-stray-track-pdb = PDB:n kappale ei ole millään PDB:n soittolistalla eikä historiassa: { $path }
# $path: the track's audio file, as the database holds it.
repair-warning-stray-track-edb = eDB:n kappale ei ole millään eDB:n soittolistalla eikä historiassa: { $path }
# $name: the playlist.
repair-warning-empty-duplicate-playlist = tyhjä kaksoissoittolista: { $name }
# $name: the playlist.
repair-warning-half-written-playlist = rekordboxin kaatuminen jätti soittolistan puoliksi kirjoitetuksi toisen soittolistan tunnisteella; poistettu: { $name }
# $name: the name the playlist gets.
repair-warning-damaged-playlist-name = rekordboxin kaatuminen vaurioitti soittolistan nimeä eikä palautuslähdettä löytynyt; nimetty uudelleen: { $name }
# $id: the playlist id. $names: the playlists that share it.
repair-warning-playlist-id-shared = rekordboxin kaatumisen jälkeen soittolistoilla on sama tunniste { $id }, eikä oikeaa voida tunnistaa: { $names }
# $error: the reason, from the OS.
repair-warning-save-failed = Korjattujen tietokantojen tallentaminen USB-tikulle epäonnistui: { $error }

# Event Log notes while the fixes run.
repair-warning-duplicate-audio-removed = ylimääräinen äänitiedostokopio poistettu: { $path }
# $track: the track's file. $path: its new analysis file.
repair-warning-analysis-separated = oma analyysitiedosto kappaleelle { $track }: { $path }
# $track: the track's USB path. $reasons: the repair-app-analysis-reason-* texts that apply, joined with ", ".
repair-warning-app-analysis = analyysitiedosto vanhentunut: { $track } ({ $reasons })
repair-app-analysis-reason-shared = jakaa toisen kappaleen tiedoston
repair-app-analysis-reason-repair-drawn = aiemman korjauksen piirtämä karkea aaltomuoto
repair-app-analysis-reason-stretched = analyysi venytti aaltomuodon versioon 0.6.6 asti
repair-app-analysis-reason-grid = beatgrid on versiota 0.3.7 edeltävässä muodossa
repair-app-analysis-reason-track-path = ei kappalepolkua
repair-app-analysis-reason-mp3-seek = MP3-hakutiedot puuttuvat
repair-warning-app-analysis-unreadable = analyysitiedostoa ei päivitetty: kappaleen { $track } ääntä ei voi analysoida
repair-warning-app-analysis-library-failed = analyysitiedostoa ei päivitetty: kirjasto ei voinut analysoida kappaletta { $track }
repair-warning-app-analysis-write-failed = analyysitiedostoa ei päivitetty kappaleelle { $track }: { $error }
repair-warning-app-analysis-check-failed = tämän sovelluksen kirjoittamia analyysitiedostoja ei tarkistettu: { $error }
repair-warning-analysis-cancelled = ei analysoitu, analyysi peruutettiin: { $track }
repair-warning-beat-grid-not-constant = beatgridiä ei kirjoitettu uudelleen (tempo ei ole tasainen): { $path }
# Seek data couldn't be made, by a repair or by analysis. $format: MP3 or FLAC. $reason: what in the
# audio file stops it (technical, not translated).
repair-warning-seek-data-skipped-replace = { $format }-hakuhakemistoa ei lisätty ({ $reason }): { $path }; korvaa se ehjällä kopiolla
repair-warning-seek-data-skipped-report = { $format }-hakuhakemistoa ei lisätty ({ $reason }): { $path }; ilmoita tästä tiedostosta (muototiedot, ei ääntä), jotta sen hakuhakemistoa voidaan tukea
# The empty analysis files fix. $path: the empty analysis file. $audio: the track's file.
repair-warning-empty-analysis-no-track = korjaus ohitettu (tyhjä analyysi): lähdeäänen yhdistämistä ei löytynyt tiedostolle { $path }
repair-warning-empty-analysis-audio-missing = korjaus ohitettu (tyhjä analyysi): lähdeääni puuttuu tiedostolle { $path } -> { $audio }
repair-warning-empty-analysis-unreadable = korjaus epäonnistui (tyhjä analyysi): lähdeäänen { $audio } analysointi ei onnistu
repair-warning-empty-analysis-length-unknown = korjaus epäonnistui (tyhjä analyysi): kappaleen pituus tuntematon tiedostolle { $audio }
# $error: the reason.
repair-warning-empty-analysis-write-failed = korjaus epäonnistui (tyhjä analyysi): { $path }: { $error }
repair-warning-relink-edb-unavailable = siirretyn äänen uudelleenlinkitys: eDB ei käytettävissä, vain PDB päivitettiin
# The unindexed audio fix. $error: why the file couldn't be read.
repair-warning-unindexed-unreadable = indeksoimaton ääni ohitettu, lukukelvoton: { $path }: { $error }
repair-warning-unindexed-no-analysis = indeksoimattomalla äänellä ei ole analyysitiedostoja USB-tikulla: { $path }
repair-warning-missing-audio-edb-unavailable = korjaus ohitettu (puuttuva ääni): eDB:tä ei voi avata luku-kirjoitustilaan

# What each fix did, one Event Log line per fix after an apply. $outcome: one of the repair-outcome-* lines
# below.
repair-log-applied = korjaus tehty: { $outcome }
repair-log-skipped = korjaus ohitettu: { $outcome }
repair-log-failed = korjaus epäonnistui: { $outcome }
# $fix: the fix's title. $detail: one of the repair-outcome-detail-* lines.
repair-outcome-applied = { $fix }: { $detail }
repair-outcome-nothing-to-apply = { $fix }: ei korjattavaa
# $error: the reason.
repair-outcome-failed = { $fix } epäonnistui: { $error }
# $outcome: the fix's repair-outcome-applied line, which the USB never got.
repair-outcome-not-saved = { $outcome } (ei tallennettu USB-tikulle)
repair-outcome-not-run = { $fix }: ei ajettu, korjattuja tietokantoja ei tallennettu
repair-outcome-read-failed = PDB:n lukeminen epäonnistui. Korjauksia ei tehty: { $error }
repair-outcome-save-failed = Korjattujen tietokantojen tallentaminen USB-tikulle epäonnistui, USB-tikun tietokannat ovat ennallaan: { $error }
# Analysis files (empty analysis files) or tracks (seek data).
repair-outcome-detail-fixed-skipped = korjattu { $fixed }, ohitettu { $skipped }
repair-outcome-detail-fixed-skipped-failed = korjattu { $fixed }, ohitettu { $skipped }, epäonnistui { $failed }
repair-outcome-detail-empty-duplicate-playlists = poistettu { $count ->
    [one] { $count } tyhjä soittolista
   *[other] { $count } tyhjää soittolistaa
  }
repair-outcome-detail-relinked = linkitetty uudelleen { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
  }
# $playlist: the USB playlist they were added to.
repair-outcome-detail-unindexed = lisätty { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} soittolistaan ”{ $playlist }”
# $detail: repair-outcome-detail-unindexed. $notes: the lines below, joined with ", ".
repair-outcome-detail-unindexed-notes = { $detail } ({ $notes })
repair-outcome-detail-unindexed-analysed = { $count } analysoitu äänestä
repair-outcome-detail-unindexed-without-analysis = { $count } ilman analyysitiedostoja
repair-outcome-detail-duplicate-copies = poistettu { $count ->
    [one] { $count } tiedosto
   *[other] { $count } tiedostoa
  }
repair-outcome-detail-bpm-key = päivitetty { $pdb ->
    [one] { $pdb } PDB-rivi
   *[other] { $pdb } PDB-riviä
} ja { $rows ->
    [one] { $rows } eDB-rivi
   *[other] { $rows } eDB-riviä
}
repair-outcome-detail-stray-tracks = poistettu { $pdb ->
    [one] { $pdb } PDB-rivi
   *[other] { $pdb } PDB-riviä
} ja { $rows ->
    [one] { $rows } eDB-rivi
   *[other] { $rows } eDB-riviä
}
# $updated: tracks whose analysis file was updated. $separated: tracks given a file of their own. $skipped: MP3s whose seek data couldn't be built, $failed: tracks left as they were (both named in the Event Log).
repair-outcome-detail-app-analysis = päivitetty { $updated ->
    [one] { $updated } analyysitiedosto
   *[other] { $updated } analyysitiedostoa
}, { $separated } uutta, { $skipped } ohitettu, { $failed } epäonnistunut

## what a fix found

# The problem line above a fix in the diagnostics' fix list. $count is the number of items
# the fix would touch.

repair-issue-app-analysis = { $count } kappaleella on sovelluksen kirjoittama vanhentunut analyysitiedosto
repair-issue-inconsistent-footers = { $count } PDB-datasivulla u5/num_rl-arvot eivät vastaa tranrf-arvoa (rekordbox 6 kaatuu tai menettää soittolistoja seuraavan tikulle kopioinnin yhteydessä)
repair-issue-damaged-page-headers = { $count } PDB-datasivulla on virheelliset sivuliput tai käytössä olevien rivien määrä ei vastaa rivien alatunnistetta (rekordbox on kaatunut kirjoittamisen aikana)
repair-issue-ec-conflict = { $count } taulussa empty_candidate osoittaa toisen taulun datasivulle (tietokanta hylätään vioittuneena päällekkäisen kirjoitusosoittimen vuoksi)
repair-issue-damaged-playlists = { $count ->
    [one] { $count } soittolistarivi
   *[other] { $count } soittolistariviä
} vaurioitunut rekordboxin kaaduttua kirjoittamisen aikana
repair-issue-empty-duplicate-playlists = { $count } tyhjällä PDB-soittolistalla on sama nimi kuin kappaleita sisältävällä soittolistalla
repair-issue-truncated-tables = { $count } taulun ilmoittama viimeinen sivu on tiedoston lopun ulkopuolella (keskeytynyt kopiointi jätti kasvuosoittimet kirjoitetun datan edelle)
# The torn-growth problem; -tail when the file also continues past next_unused_page.
repair-issue-torn-growth = PDB:ssä on merkkejä keskeytyneestä kasvattavasta kirjoituksesta (USB-tikku irrotettu kopioinnin aikana): { $count } empty_candidate-sivulla on virheellistä dataa tyhjän, uudelleenkäytettävän sivun sijaan
repair-issue-torn-growth-tail = PDB:ssä on merkkejä keskeytyneestä kasvattavasta kirjoituksesta (USB-tikku irrotettu kopioinnin aikana): { $count } empty_candidate-sivulla on virheellistä dataa tyhjän, uudelleenkäytettävän sivun sijaan. Lisäksi tiedoston loppuosa next_unused_page-arvon jälkeen on jäänyt täyttämättä.
repair-issue-t19 = PDB:n historiasivu (tt=19) ei vastaa USB-tikun kappaleita tai nimeä (vanhemmat soittimet näyttävät kappalemääräksi 0 tai 1)
repair-issue-misaligned-tracks = { $count } kappalerivillä on kohdistamaton UTF-16- tai pitkä ASCII-merkkijono (jumittaa CDJ-soittimen tai aiheuttaa yhteysvirheen selattaessa tai kappaleluetteloa avattaessa)
repair-issue-misaligned-albums = { $count } albumirivillä on kohdistamaton UTF-16-nimi (jumittaa CDJ-soittimen tai aiheuttaa yhteysvirheen selattaessa)
repair-issue-artist-layout = { $count } artistirivillä nimi on eri kohdassa kuin rekordboxin kirjoittamana (Engine DJ -soittimet näyttävät kappaleet ilman artistia; kohdistamaton UTF-16-nimi jumittaa myös CDJ-soittimia selattaessa)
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
repair-issue-bpm-key = { $count } äänitiedoston riveillä on eri BPM tai sävellaji
repair-issue-stray-tracks = { $count ->
    [one] { $count } kappalerivi ei ole
   *[other] { $count } kappaleriviä ei ole
} tietokantansa millään soittolistalla eikä historiassa
# $tracks: how many tracks share the files and need one each.
repair-issue-shared-analysis = { $count ->
    [one] { $count } analyysitiedosto
   *[other] { $count } analyysitiedostoa
} on yhteiskäytössä kappaleilla, jotka tarvitsevat omat tiedostot ({ $tracks ->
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
repair-issue-unindexed-audio = { $count } Contents-kansion äänitiedostoa puuttuu PDB:n ja eDB:n kanonisten polkujen hakemistosta
repair-issue-damaged-tracks = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
} vaurioitunut rekordboxin kaaduttua kirjoittamisen aikana; samasta tiedostosta on myös ehjä rivi
repair-issue-damaged-tracks-no-twin = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
} vaurioitunut rekordboxin kaaduttua kirjoittamisen aikana; samasta tiedostosta ei ole ehjää riviä
repair-issue-history-unshared = { $count ->
    [one] { $count } soitettu kappale
   *[other] { $count } soitettua kappaletta
  } vain toisessa tietokannassa
repair-issue-history-differs = soittohistoria eroaa tietokantojen välillä: { $pdb } soittokerran historia PDB:hen, { $edb } eDB:hen
repair-issue-history-uncomparable = soittohistoriaa ei voitu verrata: { $error }
repair-issue-strict-parity = { $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
} ei vastaa täsmälleen toisiaan tietokannoissa
repair-issue-folder-parity = { $count ->
    [one] { $count } tyhjä kansio
   *[other] { $count } tyhjää kansiota
  } vain toisessa tietokannassa

## what a fix reports it did

# How many pages, rows or tables a structural fix rewrote.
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
# The interrupted-export fix; -truncated when it also cut the unpopulated tail.
repair-detail-zeroed-pages = nollattu { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }
repair-detail-zeroed-pages-truncated = nollattu { $count ->
    [one] { $count } sivu
   *[other] { $count } sivua
  }, täyttämätön häntä katkaistu
# A damaged track row merged into its twin: per database, entries moved, duplicates dropped, rows deleted.
repair-detail-damaged-track-merged = eDB: siirretty { $edb_moved ->
    [one] { $edb_moved } merkintä
   *[other] { $edb_moved } merkintää
}, poistettu { $edb_dropped } päällekkäistä merkintää ja { $edb_deleted ->
    [one] { $edb_deleted } rivi
   *[other] { $edb_deleted } riviä
}; PDB: siirretty { $pdb_moved ->
    [one] { $pdb_moved } merkintä
   *[other] { $pdb_moved } merkintää
}, poistettu { $pdb_dropped } päällekkäistä merkintää ja { $pdb_deleted ->
    [one] { $pdb_deleted } rivi
   *[other] { $pdb_deleted } riviä
}
# A damaged track row with no twin: rebuilt from what was readable, the rest removed.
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
repair-detail-history-sync = kopioitu { $tracks ->
    [one] { $tracks } soitettu kappale
   *[other] { $tracks } soitettua kappaletta
}, kirjoitettu { $sessions } soittokerran historia

## job

# The progress bar's texts while a backend job runs: job-<command>-started when it starts,
# -progress for a step, -completed when it ends. A failed job shows its error instead.

# When a job fails without a message.
job-failed-unknown = Toiminto epäonnistui
# Why a button is off while a job runs (the tooltip of every control the job blocks), by job,
# and while the USB Playlists page's order edit is open.
job-blocks-export = Odota tikulle kopioinnin valmistumista.
job-blocks-usb-write = Odota USB-tikun muutoksen valmistumista.
job-blocks-usb-read = Odota USB-tikun tietojen lukemisen valmistumista.
job-blocks-listing = Odota lähdekansioiden lukemisen valmistumista.
job-blocks-diagnostics = Odota USB-tikun tarkistuksen tai korjauksen valmistumista.
job-blocks-scan = Odota kansioiden skannauksen valmistumista.
job-blocks-source-removal = Odota lähdekansion poiston valmistumista.
job-blocks-transcode = Odota muunnoksen valmistumista tai peruuta se.
job-blocks-analysis = Odota analyysin valmistumista tai peruuta se.
job-blocks-migration = Odota tietojen päivityksen valmistumista.
job-blocks-update = Päivitystä asennetaan.
job-blocks-usb-order-edit = Tallenna tai peruuta järjestyksen muokkaus ensin.
job-save-usb-track-metadata-edits-started = USB: Tallennetaan kappaleiden tietoja
job-save-usb-track-metadata-edits-completed = USB: Kappaleiden tiedot tallennettu
job-save-usb-track-analysis-edits-started = USB: Tallennetaan cue-pisteiden muutoksia
job-save-usb-track-analysis-edits-completed = USB: Cue-pisteiden muutokset tallennettu
job-validate-usb-root-started = USB: Tarkistetaan juurikansiota
job-validate-usb-root-completed = USB: Juurikansio tarkistettu
job-validate-usb-root-progress = USB: Tarkistetaan kansioita ja käyttöoikeuksia
job-migrate-started = Päivitetään analyysitietoja
job-migrate-completed = Analyysitiedot päivitetty
job-fetch-usb-playlists-started = USB: Luetaan soittolistoja
job-fetch-usb-playlists-completed = USB: Soittolistat luettu
job-fetch-usb-histories-started = USB: Luetaan historiaa
job-fetch-usb-histories-completed = USB: Historia luettu
job-get-usb-player-menu-config-started = USB: Ladataan soittimen valikkoa
job-get-usb-player-menu-config-completed = USB: Soittimen valikko ladattu
job-get-usb-player-menu-config-progress = USB: Luetaan valikon asetuksia
job-update-usb-player-menu-config-started = USB: Päivitetään soittimen valikkoa
job-update-usb-player-menu-config-completed = USB: Soittimen valikko päivitetty
job-update-usb-player-menu-config-progress = USB: Kirjoitetaan valikon asetuksia
job-get-usb-background-color-started = USB: Ladataan taustaväriä
job-get-usb-background-color-completed = USB: Taustaväri ladattu
job-get-usb-background-color-progress = USB: Luetaan taustaväriä
job-set-usb-background-color-started = USB: Asetetaan taustaväriä
job-set-usb-background-color-completed = USB: Taustaväri asetettu
job-set-usb-background-color-progress = USB: Kirjoitetaan taustaväriä
job-remove-usb-playlist-started = USB: Poistetaan soittolistaa
job-remove-usb-playlist-completed = USB: Soittolista poistettu
job-commit-usb-order-edit-started = USB: Tallennetaan uutta järjestystä
job-commit-usb-order-edit-completed = USB: Järjestys tallennettu
job-export-to-usb-started = USB: Kopioidaan soittolistaa tikulle
job-export-playlists-to-usb-started = USB: Kopioidaan soittolistoja tikulle
job-export-to-usb-completed = USB: Kopiointi valmis
job-run-usb-diagnostics-started = USB: Tarkistetaan tikkua
job-run-usb-diagnostics-completed = USB: Tarkistus valmis
job-check-usb-files-started = USB: Tarkistetaan tiedostoja
job-check-usb-files-completed = USB: Tiedostotarkistus valmis
job-repair-usb-diagnostics-completed = USB: Korjaus valmis
job-initialize-usb-started = USB: Luodaan kansiorakennetta
job-initialize-usb-completed = USB: Kansiorakenne valmis
job-initialize-usb-progress = USB: Luodaan ulkoisen kirjaston kansioita
job-scan-library-started = Skannataan musiikkikirjastoa
job-scan-library-progress = Etsitään äänitiedostoja
job-source-removal-started = Poistetaan lähdekansiota
job-source-removal-progress = Poistetaan kansion kappaleita kirjastosta
job-listing-started = Luetaan lähdekansioita
job-listing-files = Luetteloidaan lähdekansioiden äänitiedostoja
job-listing-tags = Luetaan kirjastosta puuttuvien tiedostojen tunnisteita
job-listing-comparing = Verrataan tiedostoja, jotka vaikuttavat kirjastossa olevien tiedostojen kopioilta
job-listing-completed = Lähdekansiot luettu
# $count: audio files found so far.
progress-detail-files-found = { $count ->
    [one] { $count } tiedosto
   *[other] { $count } tiedostoa
}
job-scan-library-completed = Kirjaston skannaus valmis
# $indexed, $updated, $removed: track counts.
job-scan-library-completed-counts = Kirjaston skannaus valmis: lisätty { $indexed }, päivitetty { $updated }, poistettu { $removed }
job-scan-rekordbox-db-progress = Luetaan työpöytäsovelluksen kirjaston tietokantaa
job-scan-rekordbox-db-completed = Työpöytäsovelluksen kirjaston tuonti valmis
# $indexed, $updated: track counts.
job-scan-rekordbox-db-completed-counts = Työpöytäsovelluksen kirjaston tuonti valmis: lisätty { $indexed }, päivitetty { $updated }
job-scan-mixxx-db-progress = Luetaan Mixxx-kirjaston tietokantaa
job-scan-mixxx-db-completed = Mixxx-kirjaston tuonti valmis
# $indexed, $updated: track counts.
job-scan-mixxx-db-completed-counts = Mixxx-kirjaston tuonti valmis: lisätty { $indexed }, päivitetty { $updated }
job-transcode-tracks-started = Muunnetaan valittuja kappaleita
# Convert…, one per finished track. $file: the file's name.
job-transcode-tracks-progress = Muunnetaan tiedostoa { $file }
# $converted, $skipped, $failed: track counts.
job-transcode-tracks-completed = Muunnos valmis: muunnettu { $converted }, ohitettu { $skipped }, epäonnistunut { $failed }
# $converted: tracks converted before the cancel.
job-transcode-tracks-cancelled = Muunnos peruutettu: muunnettu { $converted }
job-install-update-started = Tarkistetaan päivityksiä...
# $version: the new version (1.2.3), here and below.
job-install-update-downloading = Ladataan päivitystä { $version }...
job-install-update-waiting = Päivitys { $version } ladattu. Odotetaan käynnissä olevan työn valmistumista...
job-install-update-installing = Asennetaan päivitystä { $version } ja käynnistetään uudelleen...
# $error: the updater's reason, in English.
job-install-update-failed = Päivitys epäonnistui: { $error }

## migration

# The data upgrades run once after an app update. Their names, shown in the progress bar.
migration-usb-devices = Tuodaan USB-laitteita vanhoista asetuksista
migration-fingerprints = Täydennetään kappaleiden sormenjälkiä
migration-merge-usb-tracks = Yhdistetään USB-tikkujen päällekkäisiä kappaleita
migration-beat-grids = Päivitetään välimuistin beatgridejä
migration-mp3-seek = Lisätään MP3-tiedostojen hakutietoja
migration-flac-seek = Lisätään FLAC-tiedostojen hakutietoja
migration-bpm-ranges = Luetaan tempoalueita
migration-forget-export-owned-files = Poistetaan vanhoja vientitietoja
migration-file-modified-at = Tallennetaan tiedostojen muokkausaikoja numeroina
migration-usb-drive-names = Muutetaan USB-laitteiden tunnistus perustumaan aseman nimeen
migration-long-track-waveforms = Piirretään pitkien kappaleiden aaltomuodot uudelleen
migration-stratum-v1-analysis = Merkitään vanhentuneen BPM-analyysin kappaleita analysoitaviksi
migration-forget-removed-usb-drives = Poistetaan luettelosta poistettujen USB-laitteiden kappaletietoja
migration-split-analysis-engine = Jaetaan analyysimoottorin asetus erikseen BPM:lle ja sävellajille
migration-mp3-timeline = Kohdistetaan aaltomuodot, beat gridit ja cue-pisteet soittimien mukaan
migration-m3u-import-source-mtime = Tallennetaan tuotujen soittolistojen tiedostojen muokkausaikoja
migration-same-file-copies = Poistetaan saman tiedoston päällekkäisiä merkintöjä

# Event Log warnings when a data upgrade fails. $migration: the upgrade (migration-*). $error: the reason.
migration-warning-failed = { $migration } epäonnistui ({ $error }); yritetään uudelleen seuraavalla käynnistyskerralla
migration-warning-startup-failed = Tietojen päivitys käynnistyksessä epäonnistui ({ $error }); yritetään uudelleen seuraavalla käynnistyskerralla
# The Event Log entry when a data upgrade fails at startup. $error: why.
migration-failed = Tietojen päivitys epäonnistui: { $error }

## transcode

# Convert…'s choices. $format: AIFF or WAV.
transcode-choice-lossless = { $format } (häviötön)
transcode-choice-mp3 = MP3 320 kbps
# The status line after Convert…. $parts: the counts below, joined with ", ".
transcode-summary-done = Muunnos valmis: { $parts }
transcode-summary-cancelled = Muunnos peruutettu: { $parts }
# $count: tracks, here and in the next two.
transcode-summary-converted = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} muunnettu
transcode-summary-skipped = { $count } ohitettu
transcode-summary-failed = { $count } epäonnistunut
# The status line after removing transcodes. $count: the transcodes removed.
transcode-removed = Poistettu { $count ->
    [one] { $count } muunnettu tiedosto
   *[other] { $count } muunnettua tiedostoa
}
# A transcode's tooltip in the track's details. $format: MP3 320, AIFF or WAV. $size: its size ("9 MB").
transcode-tooltip = Muunnettu tiedosto: { $format } · { $size }
# $about: transcode-tooltip.
transcode-tooltip-outdated = { $about } — vanhentunut: lähdetiedosto on muuttunut. Päivitä muuntamalla uudelleen.
# The FMT column's tooltip when a USB is set: which file goes to the USB.
# $format: the track's own file, as the FMT column describes it ("FLAC · 44.1 kHz · 16-bit").
transcode-export-source = alkuperäinen: { $format }
# $format: MP3 320, AIFF or WAV. $size: its size. $source: transcode-export-source.
transcode-export-exported = Muunnettu tiedosto: { $format } · { $size }, kopioitu tälle USB-tikulle — { $source }
# $format: what it's converted to. $source: transcode-export-source.
transcode-export-convert = Muunnetaan muotoon { $format } tikulle kopioitaessa — { $source }
# $file: the track's own file, as the FMT column describes it. $format: its format's name.
transcode-export-refused = { $file } — muotoa { $format } ei voi laittaa tälle USB-tikulle: vain häviöttömiä tiedostoja sekä OGG- ja Opus-tiedostoja voi muuntaa

transcode-error-folder-in-source = muunnettujen tiedostojen kansio ei voi olla lähdekansion sisällä: skannaus lisäisi muunnetut tiedostot kirjastoon erillisinä kappaleina

# Event Log notes per track. $file: the source file's name.
transcode-skipped-not-found = { $file }: tiedostoa ei löydy
transcode-skipped-already-format = { $file }: jo tässä tiedostomuodossa
transcode-skipped-not-lossless = { $file }: ei ole häviötön tiedosto eikä OGG- tai Opus-tiedosto
transcode-skipped-up-to-date = { $file }: ajantasainen muunnettu tiedosto on jo olemassa
# $reason: why the encoder failed (from the encoder, not translated).
transcode-failed = { $file }: { $reason }

## tracklist-export

# USB History's Export Tracklist, the status line after saving the file. $history: the history's name.
tracklist-export-done = Kappaleluettelo tallennettu: { $history }
tracklist-export-cancelled = Kappaleluettelon tallennus peruutettu
tracklist-export-total = { $count ->
    [one] { $count } kappale, { $duration }
   *[other] { $count } kappaletta, { $duration }
}
tracklist-export-credit = Tehty DJ USB Tkit -sovelluksella
# The native save dialog's title, and its filter for .txt files.
tracklist-export-dialog-title = Tallenna kappaleluettelo
tracklist-export-dialog-filter-text = Teksti

## analysis

# The status line after asking for analysis. $count: the tracks queued.
analysis-submitted = Analysoidaan { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}
# $count: tracks asked for that are already being analyzed.
analysis-submitted-already = Analyysi on jo käynnissä { $count } kappaleelle
# $count: the tracks queued. $already: tracks asked for that are already being analyzed.
analysis-submitted-some-already = Analysoidaan { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}, { $already } jo käsittelyssä
analysis-submitted-none = Yksikään kappale ei tarvitse analyysia
# A queued track's tooltip.
analysis-waiting-tooltip = Odottaa analyysivuoroaan
# The progress bar.
analysis-started = Analysoidaan valittuja kappaleita
# $file: the file's name.
analysis-progress = Analysoidaan tiedostoa { $file }
# The Event Log entry when a track's analysis fails. $track: the track's title and id
# ("Title (id)"), or its id. $error: why.
analysis-job-track-failed = Kappaleen analyysi epäonnistui: { $track } - { $error }
# Stands in for $error above when the analysis gave no reason.
analysis-job-track-failed-unknown = tuntematon analyysivirhe
# The status line when the job ends. $analyzed, $failed, $incomplete: track counts.
analysis-finished = Analyysi valmis: analysoitu { $analyzed }, epäonnistunut { $failed }
analysis-finished-incomplete = Analyysi valmis: analysoitu { $analyzed }, epäonnistunut { $failed }, puutteellinen { $incomplete }
# The Event Log's line when the job ends. $count: tracks processed. $elapsed: how long it took ("1:05").
# $analyzed, $failed, $incomplete: track counts.
analysis-log = Analyysi: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} ajassa { $elapsed } (analysoitu { $analyzed }, epäonnistunut { $failed })
analysis-log-incomplete = Analyysi: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} ajassa { $elapsed } (analysoitu { $analyzed }, epäonnistunut { $failed }, puutteellinen { $incomplete })

# Event Log notes from an analysis job.
# $analyzed: tracks analyzed before the cancel. $total: tracks the job had.
analysis-cancelled = Analyysi peruutettu: { $analyzed }/{ $total ->
    [one] { $total } kappale
   *[other] { $total } kappaletta
} analysoitu
analysis-no-eligible-tracks = Analyysiin soveltuvia kappaleita ei löytynyt
# $path: the track's file. $reasons: analysis-incomplete-* joined with ", ".
analysis-track-incomplete = { $path }: { $reasons }
analysis-incomplete-no-bpm = BPM:ää ei tunnistettu
analysis-incomplete-no-duration = kesto puuttuu
analysis-incomplete-no-waveform = aaltomuoto puuttuu
# $error: why it failed.
analysis-track-failed = { $path }: { $error }

## error

# Errors several pages show, in the status line after the command's own words ("Delete failed: …").
# $id: the track's or playlist's id in the app's library.
error-track-not-found = kappaletta ei löydy: { $id }
error-playlist-not-found = soittolistaa ei löydy: { $id }
error-playlist-folder-not-found = soittolistakansiota ei löydy: { $id }
error-track-not-found-anywhere = kappaletta ei löydy kirjastosta eikä valitulta USB-tikulta
# $playlist: the USB playlist's name or id.
error-usb-playlist-not-found = USB-tikun soittolistaa ei löydy: { $playlist }
# $history: the USB history's id.
error-usb-history-not-found = USB-tikun historiaa ei löydy: { $history }
# A remove that failed (a playlist, the Essentia engine). $error: why.
error-remove-failed = Poisto epäonnistui: { $error }
# $path: the file that isn't there.
error-file-not-found = Tiedostoa ei löytynyt: { $path }
# $path: the audio file, here and in the next one.
error-audio-file-not-found = äänitiedostoa ei löydy: { $path }
error-audio-path-not-file = äänitiedoston polku ei osoita tiedostoon: { $path }
# The USB's eDB.
error-usb-edb-unreadable = USB-tikun kirjastotietokantaa (eDB) ei löydy tai sitä ei voi lukea
# $path: the track's analysis file as the USB lists it, here and in the next three.
error-usb-analysis-path-not-found = USB-tikun analyysipolkua ei löydy: { $path }
error-usb-analysis-unreadable = USB-tikun analyysitiedostoja ei voi lukea: { $path }
error-usb-analysis-empty = USB-tikun analyysitiedostot ovat tyhjät: { $path }
error-usb-analysis-missing = USB-tikun analyysitiedostot puuttuvat: { $path }
# $path: the USB folder.
error-usb-root-missing = pyydettyä usbRoot-kansiota ei ole: { $path }
# A USB command was sent without a USB root.
error-usb-root-none = Valitse ensin USB-tikku
# Refused while the data upgrade after an app update finishes.
error-data-upgrade-running = Tietojen päivitystä viimeistellään. Yritä hetken kuluttua uudelleen.

## export

# The playlist's export button with a USB selected, and its tooltip. $dir: the drive's name.
export-button = Kopioi USB-tikulle: { $dir }
export-button-tooltip = Kopioi nykyinen soittolista valitulle USB-tikulle
# The same when the USB already has a playlist of this name, so export appends to it.
# $playlist: the playlist's name. $dir: the drive's name.
export-button-append = Lisää soittolistaan ({ $playlist }) USB-tikulla: ({ $dir })
export-button-append-no-dir = Lisää soittolistaan ({ $playlist }) USB-tikulla
export-button-append-tooltip = Lisää nykyisen soittolistan kappaleet USB-tikun soittolistaan ”{ $playlist }”
# The export button with no USB selected, and its tooltip.
export-button-no-usb = Valitse ensin USB-tikku
export-button-no-usb-tooltip = Valitse ensin kelvollinen USB-kansio
# The sidebar mark: with a USB selected that has this playlist, and with none selected for one exported before.
export-mark-on-usb = Tällä USB-tikulla
export-mark-exported = Kopioitu USB-tikulle
# The playlist heading's line about what an export would copy, its parts joined with " · ".
# $count: the tracks to copy. $total: the playlist's tracks.
export-space-to-copy = Kopioitavia kappaleita: { $count }/{ $total }
export-space-all-on-usb = Kaikki kappaleet ovat USB-tikulla
# The playlist heading's line about the USB audio formats, its parts joined with " · ".
# $count: the tracks the export converts.
export-format-convert = { $count } kappaleen tiedostomuoto muunnetaan tikulle kopioitaessa
# $count: the tracks the export converts. $format: the format they're converted to, such as MP3 320.
export-format-convert-to = { $count } kappaleen tiedostomuodoksi muunnetaan { $format } tikulle kopioitaessa
# $count: the tracks the export refuses.
export-format-refused = Tälle USB-tikulle sopimattomia kappaleita: { $count }. Kopiointi on estetty.
# $count: the tracks the export refuses. $format: their format, such as FLAC.
export-format-refused-kind = Tälle USB-tikulle sopimattomia kappaleita muodossa { $format }: { $count }. Kopiointi on estetty.
# $size: the free space, such as 27.0 GB.
# $database: the database the USB lacks, "PDB" or "eDB".
export-space-creates-database = USB-tikulta puuttuu vielä { $database }: se luodaan kopioitaessa
export-space-free = USB-tikulla vapaana { $size }
# Before the line when the export doesn't fit. $line: the line.
export-space-does-not-fit = Ei mahdu: { $line }
# The status line after an export. $playlist: its name. $count: the tracks exported.
# $skipped: the tracks left out. $mode: export-sync-mirror or export-sync-additive.
export-complete = Kopiointi valmis: { $playlist } - { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}, { $skipped } ohitettu [synkronointi: { $mode }]
export-sync-mirror = peilaava
export-sync-additive = lisäävä
export-sync-purge = karsiva
# The confirmation before a purge export (Export playlists page). $usb: the USB's name.
# $playlists: the playlists chosen. $others: the other playlists on the USB. $sessions: its
# play history sessions. $tracks: its tracks no chosen playlist has. $size: their size.
export-purge-confirm = Tämän jälkeen USB-tikulle { $usb } jää vain { $playlists ->
    [one] { $playlists } valittu soittolista
   *[other] { $playlists } valittua soittolistaa
}. Tikulta poistetaan { $others ->
    [one] { $others } muu soittolista
   *[other] { $others } muuta soittolistaa
}, { $sessions } soittokerran historia ja { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
} ({ $size }). Tikulla jo olevia kappaleita ei kopioida uudelleen. Tätä ei voi perua.
# Added to export-purge-confirm when the USB has an Engine DJ library.
export-purge-confirm-engine = Engine DJ -kirjasto luodaan uudelleen ilman sen soittohistoriaa.
# The status line after the Export playlists page's export. $playlists: the playlists
# exported. $count: their tracks. $skipped: the tracks left out. $mode: export-sync-*.
batch-export-complete = Kopiointi valmis: { $playlists ->
    [one] { $playlists } soittolista
   *[other] { $playlists } soittolistaa
} - { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}, { $skipped } ohitettu [synkronointi: { $mode }]
# Why the Export playlists page's export was refused.
batch-export-error-none-selected = Valitse vähintään yksi tikulle kopioitava soittolista.
# $playlist: its name. $reason: one of the batch-export-reason-* texts.
batch-export-error-not-exportable = Soittolistaa { $playlist } ei voi kopioida tikulle: { $reason }
batch-export-error-order-needs-all = Sovelluksen soittolistajärjestyksen säilyttäminen edellyttää kaikkien soittolistojen valitsemista.
# Why a playlist on the Export playlists page can't be chosen.
batch-export-reason-empty = ei kappaleita
batch-export-reason-none-playable = yksikään kappale ei ole soittimien tukemassa tiedostomuodossa
batch-export-reason-source-missing = musiikkikansio ei ole käytettävissä
batch-export-reason-not-analyzed = osa kappaleista on vielä analysoimatta
batch-export-reason-formats = osa kappaleista on tiedostomuodossa, jota tälle USB-tikulle ei sallita
# The Export playlists page's Analyze Missing Tracks tooltip (its label is playlist-analyze-missing).
batch-export-analyze-missing-tooltip = Lisää puuttuva aaltomuoto, BPM, sävellaji ja ensimmäinen isku valittujen soittolistojen analysoimattomille kappaleille, jotta soittolistat voi kopioida tikulle. Muokkaamasi tai tuomasi BPM- ja sävellajitiedot säilyvät.
# What exporting a playlist on the Export playlists page would copy. $count: its tracks the
# USB lacks. $size: their size.
batch-export-copy = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} · { $size }
# A playlist never exported, in the page's Last exported column.
batch-export-never = Ei koskaan
# When and where a playlist was last exported, in that column. $date: when. $drive: the
# USB's name.
batch-export-last-exported = { $date } · { $drive }
batch-export-last-exported-no-drive = { $date }
# A playlist's status on the Export playlists page.
batch-export-status-new = Ei vielä USB-tikulla
batch-export-status-on-stick = USB-tikulla, sama sisältö
batch-export-status-changed = USB-tikulla, eri sisältö
batch-export-removed-on-mirror = { $count ->
    [one] { $count } kappale poistettaisiin peilaavassa viennissä
   *[other] { $count } kappaletta poistettaisiin peilaavassa viennissä
}
# The compressed status labels shown in the table; the full text above is the
# cell's tooltip.
batch-export-status-new-short = Ei tikulla
batch-export-status-on-stick-short = Sama
batch-export-status-changed-short = Eri sisältö
batch-export-removed-short = −{ $count }
# A Mixxx list's tracks the export analyzes before it copies them. $count: those tracks.
batch-export-analyzes = { $count ->
    [one] Vienti analysoi ensin { $count } kappaleen
   *[other] Vienti analysoi ensin { $count } kappaletta
}
batch-export-analyzes-short = { $count } analysoitavana
# The Export playlists page's source switch: the app's own playlists.
batch-export-source-app = Sovellus
# A folder's status when only some of its playlists are on the USB. $count: those on it.
# $total: all its playlists.
batch-export-folder-status-partly = { $count }/{ $total } USB-tikulla
# The "Use the app's track order" tick's tooltip, in additive and in mirror mode.
batch-export-force-track-order-tooltip = Tikulla jo oleviin soittolistoihin kirjoitetaan sovelluksen kappaleet sovelluksen järjestyksessä. Vain tikulla olevat kappaleet poistuvat näistä soittolistoista, mutta niiden tiedostot säilyvät. Ilman tätä valintaa uudet kappaleet lisätään loppuun ja muut säilyttävät järjestyksensä.
batch-export-force-track-order-mirror-tooltip = Peilaavassa tilassa kappaleet kirjoitetaan aina sovelluksen järjestyksessä.
# Status lines when an export is refused. The ones without an export-error-* key below
# (no space, the manifest checks) are also the error the Event Log shows.
# $required, $available: sizes, such as 1.2 GB.
export-refused-no-space = Kopiointi estetty: USB-tikulla ei ole tarpeeksi tilaa — tarvitaan noin { $required }, vapaana { $available }.
# $count: the tracks in a format the USB's formats don't allow.
export-refused-formats = Kopiointi estetty: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} on tiedostomuodossa, jota tämän USB-tikun asetukset eivät salli. Vain häviöttömiä tiedostoja sekä OGG- ja Opus-tiedostoja voi muuntaa. Lisätiedot ovat tapahtumalokissa.
# $missing: the tracks without analysis files. $total: the playlist's tracks.
export-refused-analysis-files = Kopiointi estetty: { $missing }/{ $total } kappaleen analyysitiedostot puuttuvat tai ovat vaurioituneet. Valitse kappaleet ja Analysoi uudelleen.
# $missing: the tracks not analyzed. $total: the playlist's tracks.
export-refused-not-analyzed = Kopiointi estetty: { $missing }/{ $total ->
    [one] { $total } kappale
   *[other] { $total } kappaletta
} on vielä analysoimatta. Valitse Analysoi puuttuvat kappaleet.
export-refused-read-only = USB-tikku on kirjoitussuojattu. Liitä se kirjoitettavana ennen kopiointia.
export-refused-manifest = Kopiointi estetty: tiedostoluettelon eheystarkistus epäonnistui.
export-refused-manifest-after-prune = Kopiointi valmistui virheellisesti: vanhojen tiedostojen siivous poisti tiedoston, johon kopioitu soittolista yhä viittaa. USB-tikun tietokannat kirjoitettiin; palauta ennen kopiointia otettu varmuuskopio.

# The progress bar while the job runs.
export-progress-preparing = USB: Valmistellaan kopiointia
export-progress-finalizing-export-metadata = USB: Viimeistellään kopioinnin metatietoja
export-progress-writing-engine-dj-library = USB: Kirjoitetaan Engine DJ -kirjastoa
export-progress-purging = USB: Poistetaan tiedostoja, joita ei enää käytetä
export-progress-waiting-for-writes = USB: Odotetaan tiedostojen kirjoittamisen valmistumista
# $file: the track's file name. Here and below.
export-progress-copying = USB: Kopioidaan tiedostoa { $file }
# Analyzing a Mixxx list's track before the export copies it. $title: the track's title.
export-progress-analyzing = USB: Analysoidaan { $title }
# export-progress-copying ($step) while several playlists are exported. $playlist: its name.
export-progress-batch-playlist = { $step } — { $playlist }
# Lossless tracks converted for this USB's formats.
export-progress-converting = USB: Muunnetaan tiedostoa { $file }

# Why an export was refused: the error the Event Log shows (the status line has its own text above).
export-error-busy = Toinen kopiointi tai USB-tikun muutos on vielä kesken. Yritä uudelleen sen valmistuttua.
# $path: the USB folder.
export-error-usb-missing = USB-tikun juurikansiota ei ole: { $path }
export-error-no-tracks = soittolistalla ei ole tikulle kopioitavia kappaleita
export-error-none-playable = yksikään soittolistan kappale ei ole soittimien tukemassa muodossa (MP3, AAC, WAV, AIFF, FLAC, ALAC)
export-error-none-convertible = yhtäkään soittolistan kappaletta ei voitu muuntaa tälle USB-tikulle
# $count: the tracks refused. $tracks: their files, joined with ", ".
export-error-formats = Kopiointi estetty: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} on tiedostomuodossa, jota tämän USB-tikun asetukset eivät salli. Vain häviöttömiä tiedostoja sekä OGG- ja Opus-tiedostoja voi muuntaa: { $tracks }
# $missing: tracks without analysis. $total: the playlist's tracks.
export-error-not-analyzed = Kopiointi estetty: { $missing }/{ $total } soittolistan kappaleelta puuttuu tarvittava analyysi (aaltomuoto, BPM, kesto, DAT/EXT-tiedostot). Analysoi kappaleet ensin.
# $folder: the missing source folder.
export-error-source-missing = Kopiointi estetty: lähdekansio puuttuu: { $folder }. Paikanna tai poista se ensin.
# $path: where the eDB should be.
export-error-edb-missing = eDB:tä ei löydy polusta { $path }

# Event Log warnings during an export. $path: a track's file.
export-warning-unplayable-format = ei kopioitu tikulle, soittimet eivät tue tiedostomuotoa: { $path }
export-warning-source-missing = lähdetiedosto puuttuu: { $path }
# The playlist was exported to the PDB but not to the eDB. $error: the reason.
# After copying: a file the export wrote is not on the USB. $track: the track's id. $path: the file.
export-warning-artwork-missing-after = kopioinnin tarkistusvaroitus: kappaleen ”{ $track }” kansikuva puuttuu: { $path }
export-warning-analysis-missing-after = kopioinnin tarkistusvaroitus: kappaleen ”{ $track }” analyysitiedostot puuttuvat tai ovat vaurioituneet: { $path }
# A converted copy is exported without analysis. $path: the source track's file.
export-warning-transcode-no-analysis = tiedoston { $path } muunnetulta versiolta puuttuu analyysi
# A track left out because converting it failed. $path: its file. $reason: why, from the converter.
export-warning-transcode-failed = ei kopioitu tikulle, muuntaminen epäonnistui: { $path }: { $reason }
export-warning-transcode-failed-unknown = ei kopioitu tikulle, muuntaminen epäonnistui: { $path }
# The track's cover file. $path: the file. $error: the reason, from the image library.
export-warning-artwork-source-missing = kansikuva puuttuu: { $path }
export-warning-artwork-unreadable = kansikuvan { $path } lukeminen epäonnistui: { $error }
export-warning-artwork-write-failed = kansikuvan { $path } koodaus epäonnistui: { $error }
# The track's analysis files aren't in the app's data. $track: the track's id. $path: the file looked for.
export-warning-analysis-not-made = kappaleen { $track } analyysitiedostot puuttuvat (ei DAT-polkua)
export-warning-analysis-files-missing = kappaleen { $track } analyysitiedostot puuttuvat: { $path }

# Event Log notes after writing the Engine DJ library to the USB.
# $analyzed: tracks with a beat grid and waveform.
export-engine-written = Engine DJ -kirjasto kirjoitettu (kappaleita: { $tracks }, analysoitu: { $analyzed }, soittolistoja: { $playlists })
# $error: the reason.
export-engine-not-written = Engine DJ -kirjastoa ei kirjoitettu: { $error }
# $missing: tracks without analysis. $total: all tracks.
export-engine-tracks-without-analysis = { $missing } / { $total ->
    [one] { $total } kappale
   *[other] { $total } kappaletta
  } ilman käyttökelpoista beatgridiä tai aaltomuotoa USB-tikulla; Engine-soitin analysoi ne itse ladattaessa

## track-list

# A track list's heading when its size is known (without it, format-track-count).
# $count: the tracks. $size: their size, such as 412 MB.
track-list-summary-size = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} · { $size }
# Next to the library's track count: listed files left out as identical copies of library files, and their total size.
library-copies-summary = { $count ->
    [one] { $count } kopio
   *[other] { $count } kopiota
} ({ $size })
# A track list's footer: the total length of its tracks.
# $duration: the length, as 1:02:03 or 3:45.
track-list-total-time = Yhteiskesto: { $duration }
# The same, when some tracks have no known length. $count: how many.
track-list-total-time-unknown = Yhteiskesto: { $duration } ({ $count } kappaleelta puuttuu kesto)
# The library's, which counts only analyzed tracks. $count: the tracks not analyzed yet.
track-list-total-time-unanalyzed = Yhteiskesto: { $duration } ({ $count } analysoimatta)

## format

# The decimal separator in every number the app shows ("2.5 MB", "98.5%"): one character.
# No language groups digits, so a count and an id read alike.
format-decimal-separator = ,

# A number of tracks (a list's heading, the import dialog's note on a list).
format-track-count = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}

# A size in binary units, as file managers show a USB stick's (1 KB is 1024 bytes).
# $size: the number, already rounded to the decimals the place shows.
format-size-b = { NUMBER($size) } B
format-size-kb = { NUMBER($size) } KB
format-size-mb = { NUMBER($size) } MB
format-size-gb = { NUMBER($size) } GB

## update

# The settings update line. $version: the newest release's version.
update-available = Versio { $version } on saatavilla.
# The same line for an install managed by a Linux package manager (the AUR package).
update-available-package-manager = Versio { $version } on saatavilla. Päivitä paketinhallinnan kautta.
update-check-failed = Päivitysten tarkistus epäonnistui.
update-up-to-date = Ajan tasalla.
# The banner for a release that fixes something important, or brings notable features.
# $version: the newest release's version.
update-banner-critical = Kriittinen päivitys saatavilla: { $version }
update-banner-feature = Uusia ominaisuuksia saatavilla: { $version }
# The critical banner when the release names what its critical fixes are for.
# $areas: the update-area-* names below, joined with "; ".
update-banner-critical-areas = Kriittinen päivitys saatavilla: { $version }. Korjaukset koskevat: { $areas }
# What a critical fix is for, as the critical banner lists it.
update-area-usb-database = USB-tikun tietokantoja
update-area-analysis-files = aaltomuotoja, beatgridejä ja cue-pisteitä
update-area-engine-library = USB-tikun Engine DJ -kirjastoa
update-area-audio = äänen toistoa ja muuntamista
update-area-detection = BPM:n ja sävellajin tunnistusta
update-area-app = sovellusta

## system

# The Event Log's first lines at every launch, so a support request shows the machine and
# where the app keeps its data. $threads: CPU threads. $total, $available: RAM (format-size-*).
system-resources = Järjestelmä: { $threads ->
    [one] { $threads } suoritinsäie
   *[other] { $threads } suoritinsäiettä
}, RAM-muistia { $total }, käytettävissä { $available }
# The same when the system's memory can't be read.
system-resources-ram-unknown = Järjestelmä: { $threads ->
    [one] { $threads } suoritinsäie
   *[other] { $threads } suoritinsäiettä
}, RAM-muistin määrä ei tiedossa
# $path: the app's data folder (library database, analysis files, settings).
system-data-folder = Sovelluksen tietokansio: { $path }

## settings

# The error when a language that has no catalog is saved as the app's language.
# $language: the language code that was sent.
settings-language-unknown = Tuntematon kieli: { $language }
# The Event Log warning at startup when the saved language has no catalog any more.
settings-warning-language-unavailable = Tallennettu kieli { $language } ei ole saatavilla; käytetään englantia
# This catalog's language, named in itself ("English", "Deutsch"): the settings' language list shows it.
settings-language-name = suomi
# The status line when saving the language failed. $error: why.
settings-language-failed = Kielen vaihtaminen epäonnistui: { $error }
# The native folder dialog's title, from the transcode folder's Change.
settings-transcode-folder-dialog-title = Valitse muunnettujen tiedostojen kansio
# The status line when the transcode folder can't be read or changed. $error: why it failed.
settings-transcode-folder-failed = Muunnettujen tiedostojen kansio: { $error }
# Status lines after changing the export sync mode.
settings-sync-mode-mirror-saved = Tikulle kopioinnin synkronointitila: peilaava (täsmällinen vastaavuus)
settings-sync-mode-additive-saved = Tikulle kopioinnin synkronointitila: lisäävä
# The same, when the open playlist is already on the USB, so additive export locks its order.
# $playlist: the open playlist's name.
settings-sync-mode-additive-locked = Tikulle kopioinnin synkronointitila: lisäävä — ”{ $playlist }” on jo USB-tikulla, joten sen kappalejärjestys on tässä lukittu (nykyinen järjestys säilyy).
# The same, when its column sort couldn't be saved first. $playlist: the open playlist's name.
settings-sync-mode-additive-locked-sort-failed = Tikulle kopioinnin synkronointitila: lisäävä — ”{ $playlist }” on jo USB-tikulla, joten sen kappalejärjestys on tässä lukittu (nykyisen järjestyksen tallennus epäonnistui).

## library

# The native folder dialog's title, from Add Folder.
library-source-folders-dialog-title = Valitse musiikin lähdekansiot

# The status line after a source chip's switch changes.
# $enabled: the folders and imported libraries switched on (a missing folder counts as off).
# $total: all folders plus the imported libraries still found.
library-sources-filter-status = Lähdesuodattimet: { $enabled }/{ $total } käytössä

# The status line after adding source folders and indexing them.
# $folders: how many source folders the library has now. $count: the tracks the scan found new.
library-folders-indexed = Lähdekansiot: { $folders } | luetteloitu { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}

# The status line when adding source folders saved them but indexing them failed.
# $count: the folders added. $error: why the scan failed.
library-folders-added-index-failed = Lisätty { $count ->
    [one] { $count } lähdekansio
   *[other] { $count } lähdekansiota
}, mutta luettelointi epäonnistui: { $error }

# The Analyze button's label: more than one source folder.
library-analyze-button-many = Analysoi kirjastot

# The status line while Analyze looks through the source folders.
library-analyze-scanning = Skannataan kirjaston tiedostoja...

# The status line when analyzing one track that isn't in the library yet.
library-track-not-indexed = Kappale ei ole vielä paikallisessa kirjastossa. Valitse ensin Analysoi kirjasto.

# The status line when every folder picked was already a source folder.
# $folders: how many source folders the library has.
library-folders-unchanged = Lähdekansiot eivät muuttuneet: { $folders }

# The status line after removing a source folder.
# $folders: how many source folders are left. $count: the tracks that left the library with it.
library-folder-removed = Lähdekansiot: { $folders } | poistettu kirjastosta { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}

# The status line after relocating a source folder, when every track found its file.
# $count: the tracks whose path now points into the new folder.
library-relocated = Lähdekansio paikannettu: päivitetty { $count } kappaleen polku

# The same, when some tracks still point at the old folder.
# $count: the tracks whose path was updated. $unresolved: the tracks left pointing at the old folder.
library-relocated-unresolved = Lähdekansio paikannettu: päivitetty { $count } kappaleen polku | { $unresolved ->
    [one] { $unresolved } kappale
   *[other] { $unresolved } kappaletta
} yhä löytymättä

# The relocation's status line, when indexing the new folder found files the library didn't have.
# $relocated: the relocation's own line (library-relocated or library-relocated-unresolved).
# $count: the tracks the scan indexed.
library-relocated-and-indexed = { $relocated } | luetteloitu { $count ->
    [one] { $count } uusi kappale
   *[other] { $count } uutta kappaletta
}

# The relocation's status line, when indexing the new folder failed.
# $relocated: the relocation's own line. $error: why the scan failed.
library-relocated-index-failed = { $relocated } | uuden kansion luettelointi epäonnistui: { $error }

# The status line after importing the tracks of rekordbox's desktop library (master.db).
# $new: tracks new to the library. $updated: tracks already in it that were updated.
library-import-done-rekordbox = Työpöytäsovelluksen kirjaston tuonti valmis: { $new } uutta, { $updated } päivitetty

# The same for an M3U import.
library-import-done-m3u = M3U-tuonti valmis: { $new } uutta, { $updated } päivitetty
# The same, when some of the files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-m3u-not-found = M3U-tuonti valmis: { $new } uutta, { $updated } päivitetty | tiedostoja löytymättä: { $count } (katso tapahtumaloki)

# The same, when some of the library's files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-rekordbox-not-found = Työpöytäsovelluksen kirjaston tuonti valmis: { $new } uutta, { $updated } päivitetty | tiedostoja löytymättä: { $count } (katso tapahtumaloki)

# The status line after importing the tracks of a Mixxx library.
# $new: tracks new to the library. $updated: tracks already in it that were updated.
library-import-done-mixxx = Mixxx-kirjaston tuonti valmis: { $new } uutta, { $updated } päivitetty

# The same, when some of the library's files weren't found; the Event Log lists them.
# $new, $updated: as above. $count: the files not found.
library-import-done-mixxx-not-found = Mixxx-kirjaston tuonti valmis: { $new } uutta, { $updated } päivitetty | tiedostoja löytymättä: { $count } (katso tapahtumaloki)

# Added to an import's status line when some of its files are byte-identical copies of
# library files: kept as one track, the Event Log names each. $count: the copies.
library-import-duplicate-files = { $count ->
    [one] { $count } tiedostokopio
   *[other] { $count } tiedostokopiota
} (katso tapahtumaloki)

# Scanning and importing refused.
library-error-no-source-folder = Lisää lähdekansio ennen skannausta
library-error-no-source-enabled = Ota vähintään yksi lähdekansio käyttöön ennen skannausta
# $path: the file.
library-error-source-file-missing = lähdetiedostoa ei ole: { $path }
# $folder: the source folder, here and below.
library-error-folder-not-configured = lähdekansiota ei ole määritetty: { $folder }
# Relocate: the folder picked is the one the tracks are in already.
library-error-relocate-same = Uuden kansion on oltava eri kuin vanha
library-error-relocate-missing = Uutta kansiota ei ole tai polku ei osoita kansioon: { $folder }
# The Mixxx and rekordbox imports. $error: SQLite's reason, in English. $path: the library's file. $id: the playlist's id there.
library-error-mixxx-not-found = Mixxx-kirjastoa ei löydy
library-error-mixxx-not-found-at = Mixxx-kirjastoa ei löydy: { $path }
library-error-mixxx-open = Mixxx-kirjaston avaaminen epäonnistui: { $error }
library-error-mixxx-tables = Mixxx-kirjasto avattiin, mutta library/track_locations-tauluja ei löytynyt
library-error-mixxx-query = Mixxx-kirjaston kysely epäonnistui: { $error }
library-error-mixxx-row = Mixxx-kirjaston rivivirhe: { $error }
library-error-mixxx-playlist-query = Mixxx-soittolistakysely epäonnistui: { $error }
library-error-mixxx-playlist-not-found = Mixxx-soittolistaa ei löydy: { $id }
library-error-rekordbox-not-found = master.db-tiedostoa ei löydy
library-error-rekordbox-not-found-at = master.db-tiedostoa ei löydy: { $path }
library-error-rekordbox-open = master.db-tiedoston avaaminen epäonnistui: { $error }
library-error-rekordbox-key = master.db-tiedoston salausavain ei toiminut: { $error }
library-error-rekordbox-tables = master.db avattiin, mutta djmdContent-taulua ei löytynyt (väärä avain tai versio)
library-error-rekordbox-query = master.db-kysely epäonnistui: { $error }
library-error-rekordbox-row = master.db-rivivirhe: { $error }
library-error-rekordbox-playlist-not-found = rekordbox-soittolistaa ei löydy: { $id }

# Event Log warnings from a scan. $duplicate: the file left out. $kept: the identical file the library keeps.
library-warning-duplicate-file = Sama tiedosto useassa paikassa:

    1. { $kept }
    2. { $duplicate }

    Kirjasto käyttää ensimmäistä tiedostoa. Minkä tahansa kopion voi poistaa turvallisesti.
# $folders: the folders, comma-separated.
library-warning-source-folders-missing = { $count ->
    [one] { $count } lähdekansio
   *[other] { $count } lähdekansiota
} puuttuu tai polku ei osoita kansioon: { $folders }. Paikanna tai poista puuttuvat lähdekansiot.
# $count: files; $folder: a source folder's path.
library-warning-cloud-only-files = Vain iCloudissa olevia tiedostoja kansiossa { $folder }: { $count }. Kirjasto näyttää tiedostonimet lukematta tunnisteita, joten tiedostoja ei ladata pelkkää luettelointia varten. Säilytä tiedostot tällä Macilla valitsemalla kansiolle Finderissa Säilytä ladattuna.
# Windows' version of library-warning-cloud-only-files. $count: files; $folder: a source folder's path.
library-warning-cloud-only-files-windows = Vain verkossa Dropboxissa, OneDrivessa tai iCloudissa olevia tiedostoja kansiossa { $folder }: { $count }. Kirjasto näyttää tiedostonimet lukematta tunnisteita, joten tiedostoja ei ladata pelkkää luettelointia varten. Säilytä tiedostot tällä tietokoneella asettamalla kansio Resurssienhallinnassa käytettäväksi offline-tilassa.

## scan

# Event Log notes after importing from rekordbox's or Mixxx's library. $library: rekordbox or Mixxx.
# $path: the file the library names.
scan-warning-analysis-not-found = analyysitiedostoa ei löydy: { $path }
scan-warning-artwork-not-found = kansikuvaa ei löydy: { $path }
# A track the library lists whose audio file isn't there; the import skipped it.
scan-warning-track-file-not-found = kappaleen tiedostoa ei löydy, ohitettu: { $path }
# $track: the track's file.
scan-warning-cover-not-found = kansikuvatiedostoa ei löydy: { $path } (kappale { $track })
# $error: the reason, from the OS.
scan-warning-artwork-copy-failed = kansikuvan kopiointi epäonnistui: { $path }: { $error }
scan-note-cues-imported = cue-pisteet tuotu { $count } kappaleelle
scan-note-hot-cues-imported = hot cue -pisteet tuotu { $count } kappaleelle
scan-note-cues-kept-local = Kirjaston tiedot säilytettiin { $count } kappaleelle, joiden cue-pisteet, BPM, sävellaji tai beatgrid eroavat kirjastossa { $library }
scan-note-unsupported-skipped = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} ohitettu: äänitiedostomuotoa ei tueta
scan-warning-analysis-missing = Levyltä puuttuvia analyysitiedostoja: { $count }
scan-warning-artwork-missing = { $count ->
    [one] { $count } kansikuvatiedosto
   *[other] { $count } kansikuvatiedostoa
} puuttuu tai kopiointi epäonnistui
scan-warning-cover-missing = { $count ->
    [one] { $count } kansikuvatiedosto
   *[other] { $count } kansikuvatiedostoa
} puuttuu tai kopiointi epäonnistui
scan-warning-playlist-tracks-deleted = Soittolistan ”{ $playlist }” { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} ei ole enää kirjastossa { $library }
# $count: the list's tracks left out of the playlist, as their format can never go on a USB.
scan-warning-playlist-tracks-unplayable = Soittolistalta ”{ $playlist }” jätettiin pois { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}: soittimet eivät toista suojattua AAC:ta eikä sovellus voi muuntaa sitä

## playlist

# The status lines after creating and deleting a playlist. $name: the playlist's name.
playlist-created = Soittolista luotu: { $name }
playlist-deleted = Soittolista poistettu: { $name }
# The same, for a playlist folder. $name: the folder's name.
playlist-folder-created = Kansio luotu: { $name }
playlist-folder-deleted = Kansio poistettu: { $name }
# What the dialog asks before deleting a playlist folder. $name: the folder's name.
playlist-folder-delete-confirm = Poistetaanko kansio ”{ $name }”?
# The same, for a folder that holds playlists or folders.
playlist-folder-delete-confirm-items = Poistetaanko kansio ”{ $name }”?

    Kansion sisältö siirtyy yhden tason ylemmäs. Soittolistoja ei poisteta.

# The tooltips of a folder's arrow in the sidebar.
playlist-folder-collapse = Sulje
playlist-folder-expand = Avaa

# What the dialog asks before deleting a playlist. $name: the playlist's name.
playlist-delete-confirm = Poistetaanko ”{ $name }”?

    Tämä poistaa sovelluksen soittolistan ja sen kappaleviittaukset.

# The same, for a playlist that was exported to a USB before.
playlist-delete-confirm-exported = Poistetaanko ”{ $name }”?

    Tämä poistaa sovelluksen soittolistan ja sen kappaleviittaukset.

    Soittolista on aiemmin kopioitu USB-tikulle. Voit luoda sen uudelleen tuomalla soittolistat tikulta.

# The line under a playlist's title: its last export to a USB.
# $date: when, as 2026-04-07 12:00. $drive: the USB's name, or its folder.
# $count: the tracks exported.
playlist-export-last = Kopioitu viimeksi { $date } tikulle { $drive } ({ $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}).
# The same, for an export that recorded no USB.
playlist-export-last-no-drive = Kopioitu viimeksi { $date } ({ $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}).
# The same, for an export that recorded no track count.
playlist-export-last-unknown-count = Kopioitu viimeksi { $date } tikulle { $drive } (kappalemäärä ei tiedossa).
playlist-export-last-no-drive-unknown-count = Kopioitu viimeksi { $date } (kappalemäärä ei tiedossa).
# The line while a USB is selected: whether a playlist of this name is on it.
playlist-export-on-usb = Tällä USB-tikulla.
playlist-export-not-on-usb = Ei tällä USB-tikulla.
# The same, followed by the last export. $usb: one of the two lines above.
# $last: the last export, as "Last exported …".
playlist-export-usb-and-last = { $usb } { $last }

# The status line after adding tracks to a playlist.
# $count: the tracks added. $skipped: the tracks already in it. $name: the playlist's name.
playlist-tracks-added = Lisätty { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} soittolistaan { $name }
# The same line when some of the tracks were left out: they are in a format that can never go on a USB.
# $unplayable: the tracks left out.
playlist-tracks-added-unplayable = Lisätty { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} soittolistaan { $name }. Suojattuja AAC-kappaleita jäi lisäämättä: { $unplayable }. Soittimet eivät toista suojattua AAC:ta eikä sovellus voi muuntaa sitä.

# The status line after removing tracks from a playlist.
# $count: the tracks removed. $name: the playlist's name.
playlist-tracks-removed = Poistettu { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} soittolistasta { $name }

# The playlist page's button that analyzes its tracks that still need it, and its tooltip; the
# Export playlists page's button too. $count: how many tracks need analysis, each counted once.
playlist-analyze-missing = Analysoi puuttuvat kappaleet ({ $count })
playlist-analyze-missing-tooltip = Lisää puuttuva aaltomuoto, BPM, sävellaji ja ensimmäinen isku tämän soittolistan analysoimattomille kappaleille. Muokkaamasi tai tuomasi BPM- ja sävellajitiedot säilyvät.
# The button's tooltip (it's hidden) when no track needs analysis.
playlist-analyze-missing-none-tooltip = Yksikään tämän soittolistan kappale ei tarvitse analyysia

# The tooltip on a playlist track's source icon: where its file is. $path: the file's path.
playlist-track-source-usb-not-connected = USB-tikku ei ole kytkettynä: { $path }
playlist-track-source-on-usb = USB-tikulla: { $path }
playlist-track-source-local = Paikallisessa kirjastossa: { $path }

# The Add to… dialog's note beside a playlist that holds all of the selected tracks.
playlist-membership-all = Jo soittolistalla
# The same, for one holding some of them.
# $contained: the selected tracks it holds. $selected: how many tracks are selected.
playlist-membership-some = { $contained }/{ $selected } soittolistalla

# The tooltip on a playlist's sortable columns when exporting it can't change the order on the USB.
# $name: the playlist's name.
playlist-reorder-lock-tooltip = Järjestys ei muutu USB-tikulla — ”{ $name }” on jo tikulla, ja lisäävä kopiointi säilyttää sen nykyisen kappalejärjestyksen. Uudet kappaleet lisätään valitsemassasi järjestyksessä.

playlist-error-name-empty = soittolistan nimi ei saa olla tyhjä
# Status lines when a playlist action fails. $error: why it failed.
playlist-create-failed = Soittolistan luominen epäonnistui: { $error }
playlist-folder-error-name-empty = kansion nimi ei saa olla tyhjä
playlist-folder-error-move-into-playlist = vain kansio voi sisältää muita kohteita
playlist-folder-error-move-into-itself = kansiota ei voi siirtää itsensä sisään
playlist-folder-create-failed = Kansion luominen epäonnistui: { $error }
playlist-rename-failed = Nimeäminen epäonnistui: { $error }
playlist-order-failed = Soittolistojen järjestyksen tallennus epäonnistui: { $error }
playlist-track-order-failed = Kappalejärjestyksen tallennus epäonnistui: { $error }
# Why the update-from-file refuses a playlist that wasn't imported from one.
playlist-update-not-from-file = Vain tiedostosta tuodut soittolistat voidaan päivittää tiedostosta
playlist-update-failed = Soittolistan päivitys epäonnistui: { $error }
playlist-update-file-failed = Soittolistaa ei voitu päivittää sen tiedostosta: { $error }
# What updating a playlist from its file does, and the Update button's tooltip.
playlist-update-confirm = Päivitetäänkö ”{ $name }”?

    Kappaleet ja järjestys korvataan tiedoston mukaisiksi. Soittolista pitää nimensä ja paikkansa. Kappaleet, joiden tiedostoja ei löydy, poistuvat.
playlist-update-tooltip-changed = Tiedosto on muuttunut tämän soittolistan tuonnin jälkeen.
playlist-update-tooltip-matches = Soittolista vastaa tiedostoaan.
playlist-update-tooltip-file-gone = Soittolistan tiedostoa ei löydy.
# The status line when the playlist wasn't deleted after all. $name: the playlist's name.
playlist-delete-failed = Poisto epäonnistui: { $name }

## playlist-import

# The import dialog's note on a list imported before (one not imported yet: format-track-count).
# $count: its tracks. $name: the playlist importing it again updates.
playlist-import-note-updates = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} · päivittää soittolistan ”{ $name }”

# The status line after importing one list. $name: the playlist. $count: the tracks placed in it.
playlist-import-one-imported = Soittolista { $name } tuotu: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}
# The same, when the import updated the playlist an earlier import made.
playlist-import-one-updated = Soittolista { $name } päivitetty: { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
}
# The status line after importing several lists.
# $imported: the lists imported. $count: the lists picked. $tracks: the tracks placed over all of them.
playlist-import-many = Tuotu { $imported }/{ $count ->
    [one] { $count } soittolista
   *[other] { $count } soittolistaa
}: { $tracks ->
    [one] { $tracks } kappale
   *[other] { $tracks } kappaletta
}
# Added to an import's status line after " | ". $count: the list entries not placed.
playlist-import-skipped = { $count ->
    [one] { $count } kappale
   *[other] { $count } kappaletta
} ohitettu (katso tapahtumaloki)
# Added to an import's status line after " | ". $count: the lists that failed. $names: their names, comma-separated.
playlist-import-failed-lists = { $count } epäonnistui: { $names } (katso tapahtumaloki)

# An imported list none of whose tracks could be added. $count: the tracks it lists. $playlist: its name.
playlist-import-error-nothing-imported = Soittolistan ”{ $playlist }” { $count } kappaleesta yhtäkään ei voitu tuoda: tiedostoja ei löytynyt tältä tietokoneelta tai niiden muotoa ei tueta
# The status line when a library's lists can't be read. $library: rekordbox or Mixxx. $error: why.
playlist-import-list-failed = Kirjaston { $library } soittolistojen lukeminen epäonnistui: { $error }

# The Event Log entry for one list that could not be imported.
# $library: rekordbox or Mixxx. $playlist: the list's name. $error: why.
playlist-import-item-failed = Soittolistan tuonti kirjastosta { $library }: { $playlist }: { $error }
# The file dialog of the M3U import's "Choose playlist file…".
playlist-import-m3u-files-dialog-title = Valitse soittolistatiedostot
# Its filter: the M3U files.
playlist-import-m3u-filter = Soittolistat
# The folder dialog of the M3U import's "Choose folder of playlists…".
playlist-import-m3u-folder-dialog-title = Valitse soittolistakansio
# Why a folder picked in "Choose folder of playlists…" imported nothing. $folder: its path.
playlist-import-m3u-folder-empty = kansiossa { $folder } tai kolmella tasolla sen alla ei ole soittolistatiedostoja
# The Event Log entry for an M3U listing more entries than one import takes.
# $limit: the most entries taken.
playlist-import-m3u-capped = Vain ensimmäiset { $limit ->
    [one] { $limit } merkintä
   *[other] { $limit } merkintää
} otettiin mukaan; loput jätettiin pois
# The status line when no list could be imported. $library: rekordbox or Mixxx. $error: the first failure's reason.
playlist-import-one-failed = Soittolistan tuonti kirjastosta { $library } epäonnistui: { $error }
playlist-import-many-failed = Soittolistojen tuonti epäonnistui: { $error }

## selection-bar

# The tooltip of the selection bar's time when some selected tracks have no length yet.
# $count: how many of them.
selection-bar-duration-unknown = { $count } valitulta kappaleelta puuttuu vielä kesto
# The same in the library, whose time counts only analyzed tracks. $count: the selected tracks not analyzed yet.
selection-bar-duration-unanalyzed = { $count ->
    [one] { $count } valittu kappale
   *[other] { $count } valittua kappaletta
} on vielä analysoimatta
# The selection bar's total length of the selected tracks.
# $duration: the length, as 1:02:03 or 3:45.
selection-bar-duration = · { $duration }
# The same, when some of them have no length yet (or aren't analyzed, in the library), so the total is at least this.
selection-bar-duration-at-least = · { $duration }+

## group-edit

# The status line when saving track details fails. $error: why it failed.
group-edit-save-failed = Kappaleiden tietojen tallennus epäonnistui: { $error }

## track-detail

# The status line after saving genre, rating or release date of tracks.
# $count: the tracks saved.
track-detail-saved = Tallennettu { $count } kappaleen tiedot
# The same, for tracks on the USB.
# $count: the tracks saved.
track-detail-saved-usb = Tallennettu { $count } kappaleen tiedot USB-tikulle

# The progress bar while the job runs.
track-detail-progress-checking-tracks = USB: Tarkistetaan kappaleita
track-detail-progress-writing-pdb = USB: Kirjoitetaan PDB:tä
track-detail-progress-writing-edb = USB: Kirjoitetaan eDB:tä

# $min, $max: the earliest and latest year allowed.
track-detail-error-release-date = julkaisupäivän on oltava muodossa VVVV, VVVV-KK tai VVVV-KK-PP ja välillä { $min }–{ $max }

## track-detail-cues

# The status line after saving a track's cues. $count: the cues saved.
track-detail-cues-saved = Tallennettu { $count ->
    [one] { $count } cue-piste
   *[other] { $count } cue-pistettä
}
# The same, when the track's analysis cache couldn't be rewritten yet.
# $count: the cues saved.
track-detail-cues-saved-no-cache = Tallennettu { $count ->
    [one] { $count } cue-piste
   *[other] { $count } cue-pistettä
} (analyysivälimuistia ei ole vielä päivitetty)
# The same, for a track on the USB. $count: the cues saved.
track-detail-cues-saved-usb = Tallennettu { $count ->
    [one] { $count } cue-piste
   *[other] { $count } cue-pistettä
} USB-tikulle

# The progress bar while the job runs.
track-detail-cues-progress-checking-track = USB: Tarkistetaan kappaletta
track-detail-cues-progress-writing-analysis-files = USB: Kirjoitetaan analyysitiedostoja
track-detail-cues-progress-updating-library-track = Päivitetään kirjaston kappaletta

# Saving the cue editor. $path: the track's file on the USB.
track-detail-cues-error-not-in-usb-database = tämä kappale ei ole USB-tikun soitintietokannassa, joten sitä ei voi muokata tikulla ({ $path }). Korjaa USB kohdassa Tarkistus ja korjaus voi lisätä sen.
# $path: the track's file on the USB. $database: "PDB" or "eDB".
usb-warning-track-missing-from-database = { $path } puuttuu USB-tikun tietokannasta { $database }, joten muutos tallennettiin vain toiseen tietokantaan. Korjaa USB kohdassa Tarkistus ja korjaus lisää sen.
# $key: the key as typed.
track-detail-cues-error-unknown-key = tuntematon sävel: { $key }
# $max: the most cue points a track can have (8).
track-detail-cues-error-too-many = cue-pisteitä saa olla enintään { $max }
track-detail-cues-error-bpm-range = BPM:n on oltava suurempi kuin 0 ja enintään 999
# The status line when saving the cues fails. $error: why it failed.
track-detail-save-cues-failed = Cue-pisteiden tallennus epäonnistui: { $error }

## playback

# Where a track plays from, in the status line below.
playback-source-library = Kirjasto
playback-source-usb = USB
# The status line while a track plays.
# $source: where it plays from (above). $track: "Artist - Title", or the title alone.
playback-playing = Toistetaan lähteestä { $source }: { $track }

## track-table

# The BPM and key pills' tooltips: where the track's BPM or key came from, when not from this app's analysis.
track-table-source-user = Asetettu käsin
track-table-source-mixxx = Mixxxistä
track-table-source-rekordbox = rekordboxista
# The same, for a BPM or key this app's analysis found. $analyzer: the analyzer's id, such as stratum-v4 or essentia.
track-table-source-analyzer = Analysoitu moottorilla: { $analyzer }

# The FMT badge for a file with no extension.
track-table-format-unknown = Tuntematon
# Parts of the FMT badge's tooltip ("44.1 kHz · 16-bit").
# $khz: the sample rate in kHz. $bits: the bit depth. $kbps: the bitrate.
track-table-format-sample-rate = { NUMBER($khz) } kHz
# The Sample Rate cell, with the kHz unit in its column header.
track-table-format-sample-rate-value = { NUMBER($khz) }
track-table-format-bit-depth = { $bits }-bittinen
track-table-format-bitrate = { $kbps } kbps
# $lufs: the track's integrated loudness. $db: its sample peak, dBFS.
track-table-format-loudness = { NUMBER($lufs) } LUFS
track-table-format-peak = huipputaso { NUMBER($db) } dBFS

## format-compat

# The FMT badge tooltip's warning when players may not play a library or USB file.
format-compat-unlisted = Tuntematon tiedostomuoto
format-compat-never-on-usb = Soittimet eivät toista tätä tiedostomuotoa eikä sovellus voi muuntaa sitä. Kappaletta ei voi lisätä soittolistoille.
format-compat-converted-on-export = Soittimet eivät toista tätä tiedostomuotoa. Tikulle kopioitaessa se muunnetaan tikun sallimaan muotoon.
format-compat-wav-extensible-autofix = Käyttää laajennettua WAV-otsaketta (WAVE_FORMAT_EXTENSIBLE), jota osa CDJ-soittimista ei hyväksy. Muunnetaan tavalliseksi PCM:ksi tikulle kopioitaessa.
format-compat-wav-extensible-unsupported = Käyttää laajennettua WAV-otsaketta ja poikkeavaa alimuotoa. Turvallinen muunnos ei onnistu, eikä tiedosto välttämättä soi CDJ-soittimilla.
format-compat-wave-extension = Käyttää .wave-päätettä, jota CDJ-soittimet eivät tunnista. Tikulle kopioidaan .wav-päätteellä.
# $format: FLAC, ALAC, AIFF, WAV, MP3 or AAC.
format-compat-not-allowed-on-usb = { $format } ei ole sallittu tällä USB-tikulla (USB-tikun äänimuodot)
format-compat-outside-wav = WAV-tuen ulkopuolella (16/24 bittiä, 44,1/48/96 kHz)
format-compat-outside-mp3-sample-rate = MP3:n näytteenottotaajuutta ei tueta
format-compat-outside-mp3-bitrate = MP3:n bittinopeutta ei tueta
format-compat-outside-aac = AAC-tuen ulkopuolella (16–320 kbps, 16/22,05/24/32/44,1/48 kHz)
format-compat-outside-m4a = .m4a-tiedostojen AAC/ALAC-tuen ulkopuolella
# $format: FLAC or AIFF.
format-compat-outside-lossless = Muodon { $format } tuen ulkopuolella (16/24 bittiä, 44,1/48/88,2/96 kHz)

## track-row

# A track row's title and artist when the file has none.
track-row-unknown-title = Unknown Title
track-row-unknown-artist = Unknown Artist
# The cue button's tooltip on a row that has cues, a beat grid set by hand, or both.
# $count: the track's cues.
track-row-edit-mark-cues = { $count ->
    [one] { $count } cue-piste
   *[other] { $count } cue-pistettä
}. Muokkaa cue-pisteitä ja beatgridiä
track-row-edit-mark-grid = Beatgrid asetettu käsin. Muokkaa cue-pisteitä ja beatgridiä
track-row-edit-mark-cues-grid = { $count ->
    [one] { $count } cue-piste
   *[other] { $count } cue-pistettä
}, beatgrid asetettu käsin. Muokkaa cue-pisteitä ja beatgridiä

## ui-add-to

ui-add-to-apply = Lisää
ui-add-to-create = Luo
ui-add-to-list-aria-label = Soittolistat
ui-add-to-new-name-aria-label = Uuden soittolistan nimi
ui-add-to-new-name-placeholder = Uusi soittolista
ui-add-to-title = Lisää soittolistoille
# The dialog's title. $count: how many tracks are selected.
ui-add-to-title-count = { $count ->
    [one] Lisää { $count } kappale soittolistoille
   *[other] Lisää { $count } kappaletta soittolistoille
}
# The list when there are no playlists.
ui-add-to-empty = Ei vielä soittolistoja. Luo ensimmäinen alla.

## ui-backups

ui-backups-delete-title = Poista varmuuskopio
ui-backups-intro = Jokainen varmuuskopio sisältää USB-tikun molemmat tietokannat: vanhan PDB:n ja uuden eDB:n.
ui-backups-load-failed = Varmuuskopioiden lataaminen epäonnistui
ui-backups-refresh = Päivitä
ui-backups-restore = Palauta
ui-backups-restore-title = Palauta varmuuskopio

## ui-colour

# rekordbox's colours, for tracks and a USB's background.
ui-colour-pink = Pinkki
ui-colour-red = Punainen
ui-colour-orange = Oranssi
ui-colour-yellow = Keltainen
ui-colour-green = Vihreä
ui-colour-aqua = Turkoosi
ui-colour-blue = Sininen
ui-colour-purple = Violetti
ui-colour-none = Ei väriä

## ui-common

# A remove action: a button, or the × on a chip or list row (its tooltip and aria-label).
ui-common-remove = Poista
# A delete action's button (a playlist, a backup).
ui-common-delete = Poista
# The × that closes a banner or the progress bar (its aria-label).
ui-common-dismiss = Sulje
# A drag handle's tooltip and aria-label: playlists, track rows, the column editor's rows.
ui-common-drag-to-reorder = Muuta järjestystä raahaamalla
# A play button: a track row's, and the cue editor's while paused.
ui-common-play = Toista
# A waveform's or cue's tooltip: clicking plays from that point.
ui-common-play-from-here-tooltip = Toista tästä
# Analyzes again: the selection bar's button and an analyzed track row's.
ui-common-reanalyze = Analysoi uudelleen
# Removes tracks from the open playlist: the selection bar's button, a row's button tooltip.
ui-common-remove-from-playlist = Poista soittolistalta
# The status line when analyzing fails. $error: the error's message.
ui-common-analyze-failed = Analyysi epäonnistui: { $error }
# The status line when playback fails. $error: the error's message.
ui-common-playback-failed = Toisto epäonnistui: { $error }
# An empty list's summary (Backups, Event Log).
ui-common-no-entries = Ei merkintöjä
# Imports playlists: the sidebar's button that opens the import dialog, and the dialog's button.
ui-common-import = Tuo
# Nothing is going on: the status line (at startup, once playback stops) and the progress bar.
ui-common-idle = Valmiustilassa
# Opens the newer version's download page (update banner, Settings).
ui-common-update-download = Lataa
# Installs the newer version and restarts the app (update banner, Settings).
ui-common-update-restart = Päivitä ja käynnistä uudelleen
# A track's fields, as labels in the cue editor and the selection bar's Edit… dialog.
ui-common-genre = Genre
ui-common-release-date = Julkaisupäivä
ui-common-rating = Arvio
ui-common-colour = Väri
# The pages' names, wherever a page is named: its title, the button or link that opens it.
ui-common-backups = Varmuuskopiot
ui-common-event-log = Tapahtumaloki
ui-common-settings = Asetukset
ui-common-media-library = Musiikkikirjasto
ui-common-usb-playlists = USB-tikun soittolistat
ui-common-usb = USB
# The language choice: Settings and the Quick Start dialog.
ui-common-language = Kieli
# Tracks are loading: the startup progress bar and a track table's placeholder.
ui-common-loading-tracks = Ladataan kappaleita...
ui-common-loading-playlists = Ladataan soittolistoja...
ui-common-cancel = Peruuta
# The confirm dialog's title and button when the asker names none.
ui-common-confirm = Vahvista
ui-common-save = Tallenna
ui-common-close = Sulje

## ui-convert

# Under the Convert… dialog's choices.
# $folder: the folder the converted files are saved in.
ui-convert-folder-hint = Tallennetaan kansioon { $folder } (vaihda asetuksista).
ui-convert-apply = Muunna
ui-convert-format = Tiedostomuoto
ui-convert-intro = Luo jokaisesta valitusta häviöttömästä kappaleesta sekä OGG- tai Opus-kappaleesta uuden tiedoston soittimille, jotka eivät lue FLAC-, ALAC-, OGG- tai Opus-muotoa. Kappale pysyy samana: kirjastoon ei tule uutta riviä, ja cue-pisteet sekä muokkaukset säilyvät.
ui-convert-remove = Poista muunnetut tiedostot
ui-convert-remove-tooltip = Poista valittujen kappaleiden muunnetut tiedostot
ui-convert-title = Muunna kappaleet
# The dialog's title. $count: how many tracks are selected.
ui-convert-title-count = { $count ->
    [one] Muunna { $count } kappale
   *[other] Muunna { $count } kappaletta
}

## ui-cover-img

ui-cover-img-alt = kansikuva

## ui-drive-name

# The name dialog, when the connected drive carries a name another drive here already has.
# $name: the name it carries.
ui-drive-name-conflict = Aseman nimi on ”{ $name }”, mutta tämä tietokone tuntee sillä nimellä eri aseman. Kyseessä on todennäköisesti sen kopio. Anna tälle oma nimi, jotta niiden varmuuskopiot pysyvät erillään.
ui-drive-name-input-placeholder = esim. Keikkatikku
ui-drive-name-intro = Anna USB-tikulle nimi, jotta varmuuskopiot ja paikallinen välimuisti voidaan yhdistää siihen myös toisella tietokoneella. Jos USB-asemalla on taltion nimi, se on valmiina alla. Muokkaa sitä tai anna oma nimi. Jokainen asema tarvitsee oman nimen, vaikka usealla olisi sama taltion nimi.
ui-drive-name-rename-note = Aseman varmuuskopiot ja paikallinen välimuisti säilyvät uuden nimen alla.
ui-drive-name-skip = Ei nyt
ui-drive-name-title-name = Nimeä asema
ui-drive-name-title-rename = Nimeä asema uudelleen

## ui-event-log

ui-event-log-clear = Tyhjennä
ui-event-log-coalesced-occurrences-tooltip = Yhdistetyt tapahtumakerrat
ui-event-log-level = Taso
ui-event-log-level-filter-all = Kaikki
ui-event-log-level-filter-error = Virhe
ui-event-log-level-filter-info = Tieto
ui-event-log-level-filter-warn = Varoitus
# An Event Log row's level.
ui-event-log-row-level-error = virhe
ui-event-log-row-level-info = tieto
ui-event-log-row-level-warn = varoitus
ui-event-log-open-file = Avaa lokitiedosto
ui-event-log-open-file-tooltip = Avaa tämän käyttökerran koko loki tekstinkatseluohjelmassa. Tässä luettelossa säilyvät vain uusimmat merkinnät.
ui-event-log-source = Lähde
# The header Event Log button's label with errors logged while it was closed.
# $count: how many.
ui-event-log-button-new-errors = { $count ->
    [one] Tapahtumaloki, { $count } uusi virhe
   *[other] Tapahtumaloki, { $count } uutta virhettä
}
# The same, when a USB report links to details in the log.
ui-event-log-button-linked-details = Tapahtumaloki, sisältää USB-raportin lisätietoja
# The same button while the Event Log is open: it goes back to the page the log was opened from.
ui-event-log-button-back = Takaisin edelliselle sivulle
# The count above the list. $count: the entries shown.
ui-event-log-summary-count = { $count ->
    [one] { $count } tapahtuma
   *[other] { $count } tapahtumaa
}
# The same, when some entries repeat. $count: the entries shown.
# $occurrences: how many times they happened in all.
ui-event-log-summary-count-repeats = { $count ->
    [one] { $count } tapahtuma ({ $occurrences } kertaa)
   *[other] { $count } tapahtumaa ({ $occurrences } kertaa)
}
# An entry's code when it has none, shown in brackets.
ui-event-log-unknown-code = tuntematon
# The list when no entry matches the filters.
ui-event-log-empty = Ei tapahtumia
# The status line when the log file can't be opened. $error: the error's message.
ui-event-log-open-file-failed = Lokitiedoston avaaminen epäonnistui: { $error }

## ui-export-playlists

# The Export playlists page: several playlists to the USB as one export.
ui-export-playlists-title = Kopioi soittolistat USB-tikulle
# The title with the USB's name. $name: the USB's name.
ui-export-playlists-title-usb = Kopioi soittolistat tikulle { $name }
ui-export-playlists-select-all = Valitse kaikki soittolistat
ui-export-playlists-select-changed = Uudet ja muuttuneet
ui-export-playlists-select-changed-tooltip = Valitse vain soittolistat, joita tikulla ei vielä ole tai joiden sisältö eroaa tikulla olevasta
ui-export-playlists-table-aria-label = Tikulle kopioitavat soittolistat
ui-export-playlists-columns-intro = Valitse näytettävät sarakkeet ja järjestä ne raahaamalla. Tällä taulukolla on oma asettelunsa.
# The table's column headings. The compressed labels are shown; the tooltips
# carry the full wording.
ui-export-playlists-col-name = Soittolista
ui-export-playlists-col-tracks = Kpl
ui-export-playlists-col-tracks-tooltip = Soittolistan kappalemäärä
ui-export-playlists-col-size = Koko
ui-export-playlists-col-copy = Kopioitava
ui-export-playlists-col-copy-tooltip = Mitä kopiointi lisäisi USB-tikulle
ui-export-playlists-col-status = USB-tila
ui-export-playlists-col-status-tooltip = Soittolistan tila USB-tikulla
ui-export-playlists-col-last-exported = Viimeksi
ui-export-playlists-col-last-exported-tooltip = Milloin soittolista on viimeksi kopioitu
ui-export-playlists-section-app = Sovelluksen soittolista
ui-export-playlists-section-rekordbox = rekordbox
ui-export-playlists-section-mixxx = Mixxx
ui-export-playlists-section-compare-rekordbox = rekordboxissa
ui-export-playlists-section-compare-mixxx = Mixxxissä
ui-export-playlists-section-compare-rekordbox-tooltip = Kutakin sovelluksen soittolistaa vastaava rekordboxin soittolista vertailua varten. Näitä sarakkeita ei viedä
ui-export-playlists-section-compare-mixxx-tooltip = Kutakin sovelluksen soittolistaa vastaava Mixxxin soittolista vertailua varten. Näitä sarakkeita ei viedä
ui-export-playlists-group-compare-rekordbox = rekordboxissa (verrataan sovelluksen soittolistaan)
ui-export-playlists-group-compare-mixxx = Mixxxissä (verrataan sovelluksen soittolistaan)
# The Export playlists page's source switch (App | rekordbox | Mixxx), for screen readers.
ui-export-playlists-source = Vie lähteestä
ui-export-playlists-source-app-tooltip = Vie sovelluksen soittolistat
ui-export-playlists-source-rekordbox-tooltip = Vie rekordboxin soittolistat suoraan sen kirjastosta rekordboxin analyyseineen, cueineen ja kansikuvineen tuomatta niitä sovellukseen
ui-export-playlists-source-mixxx-tooltip = Vie Mixxxin soittolistat ja cratet tuomatta niitä sovellukseen. Kappaleet, joita sovellus ei ole analysoinut, analysoidaan viennin aikana
ui-export-playlists-col-state = Tila
ui-export-playlists-count-source-tooltip = Tuotu tästä { $library }-soittolistasta: { $playlist } ({ $count } kpl)
ui-export-playlists-count-same-name-tooltip = Samanniminen kuin tämä { $library }-soittolista: { $playlist } ({ $count } kpl)
# The external playlist length columns' tooltips. $library: the external library's name;
# $playlist: its playlist's name; $duration: its total length.
ui-export-playlists-length-source-tooltip = Tuotu tästä { $library }-soittolistasta: { $playlist } ({ $duration })
ui-export-playlists-length-same-name-tooltip = Samanniminen kuin tämä { $library }-soittolista: { $playlist } ({ $duration })
ui-export-playlists-count-none-tooltip = Vastaavaa { $library }-soittolistaa ei löytynyt
ui-export-playlists-count-unavailable-tooltip = { $library}-kirjastoa ei löytynyt
ui-export-playlists-empty = Ei kopioitavia soittolistoja. Kytke ensin USB-tikku ja luo soittolista.
# How many are chosen. $count: the chosen playlists. $total: those that can be chosen.
ui-export-playlists-count = { $count }/{ $total } valittu
ui-export-playlists-force-order = Käytä sovelluksen soittolistajärjestystä
# Beside the playlist-order tick: why it's off, and what it does.
ui-export-playlists-force-order-needs-all = Valitse kaikki soittolistat, jotta voit käyttää tätä
ui-export-playlists-force-order-hint = Soittolistat tulevat USB-tikun luettelon alkuun tässä järjestyksessä. Ilman tätä valintaa tikulla jo olevat soittolistat säilyttävät paikkansa ja uudet tulevat alkuun.
ui-export-playlists-force-track-order = Käytä sovelluksen kappalejärjestystä tikulla jo olevissa soittolistoissa
ui-export-playlists-purge = Karsi: jätä tikulle vain nämä soittolistat
ui-export-playlists-purge-hint = Kaikki näiden soittolistojen ulkopuolinen sisältö ja soittohistoria poistetaan. USB-tikulle jätetään vain valitut soittolistat sisältöineen. Tikun asetukset säilyvät.
# The confirmation dialog before a purge export (its text: export-purge-confirm).
ui-export-playlists-purge-confirm-title = Karsitaanko USB-tikun sisältö?
ui-export-playlists-purge-confirm = Karsi ja kopioi tikulle
# The export button. $count: the chosen playlists.
ui-export-playlists-run = { $count ->
    [one] Kopioi { $count } soittolista tikulle
   *[other] Kopioi { $count } soittolistaa tikulle
}
# The export button with the USB's name. $count: the chosen playlists. $name: the USB's name.
ui-export-playlists-run-usb = { $count ->
    [one] Kopioi { $count } soittolista tikulle { $name }
   *[other] Kopioi { $count } soittolistaa tikulle { $name }
}
# The export button with Purge ticked. $count: the chosen playlists.
ui-export-playlists-run-purge = { $count ->
    [one] Karsi ja kopioi { $count } soittolista tikulle
   *[other] Karsi ja kopioi { $count } soittolistaa tikulle
}
# The same with the USB's name. $count: the chosen playlists. $name: the USB's name.
ui-export-playlists-run-purge-usb = { $count ->
    [one] Karsi ja kopioi { $count } soittolista tikulle { $name }
   *[other] Karsi ja kopioi { $count } soittolistaa tikulle { $name }
}
# The status line when the page can't be loaded. $error: why.
ui-export-playlists-load-failed = Kopioitavien soittolistojen lataaminen epäonnistui: { $error }

## ui-group-edit

ui-group-edit-apply = Käytä
ui-group-edit-intro = Vain muuttamasi kentät tallennetaan. Muut tiedot säilyvät kullakin kappaleella ennallaan. Tyhjä kenttä poistaa tiedon.
# A field's placeholder, or beside the rating, when the selected tracks differ.
ui-group-edit-mixed = Eri arvoja
ui-group-edit-release-date-tooltip = VVVV-KK-PP, VVVV-KK tai VVVV: pelkkä kuukausi tai vuosi täydennetään tikulle kopioitaessa
# The release date field's placeholder when the selected tracks share no date.
ui-group-edit-release-date-placeholder = VVVV-KK-PP
ui-group-edit-title = Muokkaa kappaleita
# The dialog's title. $count: how many tracks are selected.
ui-group-edit-title-count = Muokkaa kappaleita ({ $count })
# The status line while a USB save waits for another USB job.
ui-group-edit-waiting-for-usb-job = Odotetaan USB-tikun käynnissä olevan työn valmistumista ennen tallennusta...

## ui-header

# The header's drive badge, when a drive is connected but has no name yet.
ui-header-usb-name-badge-unnamed = Nimetön
# The header's drive badge, when no drive is connected.
ui-header-usb-name-badge-not-connected = Ei kytkettynä
ui-header-usb-name-badge-name-tooltip = Nimeä asema
ui-header-usb-name-badge-rename-tooltip = Nimeä asema uudelleen

ui-header-badge-none = Ei aktiivista soittolistaa
ui-header-help = Ohje
ui-header-playlist-badge = Soittolista
# The Settings button's label when an update is available.
ui-header-settings-update-available = Asetukset (päivitys saatavilla)
ui-header-update-banner-view-release = näytä julkaisu

## ui-help

ui-help-aria-label = Pikaohje
ui-help-close-aria-label = Sulje ohje
ui-help-donate-heading = Tue DJ USB Tkit -sovellusta
ui-help-donate-open = Avaa tukisivu
ui-help-donate-text = Tukivaihtoehdot löytyvät chiph.art-sivustolta, jossa maksulinkit pidetään ajan tasalla.
ui-help-step-analyze = Analysoi:
ui-help-step-analyze-text = Tarkista kansioiden muutokset ja analysoi kappaleet valitsemalla ”Analysoi kirjasto”.
ui-help-step-export = Kopioi tikulle:
ui-help-step-export-text = Avaa soittolista ja valitse ”Kopioi USB-tikulle”.
ui-help-step-folders = Lisää kansioita:
ui-help-step-folders-text = Lisää musiikkikansiot kirjaston ”+ Lisää kansio” -painikkeella.
ui-help-step-playlist = Luo soittolista:
ui-help-step-playlist-text = Luo soittolista sivupalkin ”+ Uusi” -painikkeella ja lisää siihen kappaleita kirjastosta tai USB-tikulta.
ui-help-step-usb = Kytke USB-tikku:
ui-help-step-usb-text = Avaa USB-sivu ja valitse ulkoisen kirjaston sisältävä USB-tikku.
ui-help-title = Pikaohje

## ui-job

ui-job-cancel-analysis = Peruuta analyysi
ui-job-cancel-transcode-aria-label = Peruuta muunnos
ui-job-cancel-transcode-title = Peruuta muunnos (valmiit tiedostot säilyvät)
# The progress bar's text while a job runs with no step of its own.
ui-job-working = Käsitellään...
# After the elapsed time while analysis is paused.
ui-job-paused = tauolla
# A backend job's progress bar when it finished or failed without a message.
ui-job-done = Valmis
ui-job-failed = Epäonnistui
# The analysis pause button's label while paused.
ui-job-resume-analysis = Jatka analyysia
ui-job-pause-analysis = Keskeytä analyysi
ui-job-progress = Eteneminen
ui-job-progress-aria-label = Toiminnon eteneminen

## ui-library

ui-library-add-source = + Lisää kansio
ui-library-analyze-library = Analysoi kirjasto
ui-library-filter-source-aria-label = Suodata lähteen mukaan
ui-library-folders = Kansiot
ui-library-import-from-mixxx = Tuo Mixxxistä
ui-library-import-from-rekordbox = Tuo rekordboxista
ui-library-libraries = Kirjastot
ui-library-search-placeholder = Hae nimellä, artistilla, albumilla, genrellä tai vuodella
ui-library-source-filter-indicator = Suodatettu
ui-library-sources = Lähteet
ui-library-toggle-mixxx-library-aria-label = Näytä tai piilota Mixxx-kirjasto
ui-library-toggle-rekordbox-library-aria-label = Näytä tai piilota rekordbox-kirjasto
# The tooltip of an imported library's chip before its tracks are imported.
ui-library-chip-not-imported-rekordbox-tooltip = Ei vielä tuotu: tuo rekordboxista painamalla ↻
ui-library-chip-not-imported-mixxx-tooltip = Ei vielä tuotu: tuo Mixxxistä painamalla ↻
# A source folder chip whose folder is gone: the chip's tooltip, its switch's label,
# and its name's tooltip. $path: the folder.
ui-library-folder-missing-tooltip = Lähdekansio puuttuu. Paikanna klikkaamalla.
ui-library-folder-missing-aria-label = Lähdekansio puuttuu
ui-library-folder-missing-path-tooltip = Kansio puuttuu. Paikanna klikkaamalla: { $path }
# The status line while picking a source folder's new place. $path: the folder that's missing.
ui-library-relocate-starting = Paikanna lähdekansio: { $path }
# The library before any source is set up: its heading and buttons.
ui-library-empty-heading = Aloita lisäämällä musiikkikansio
ui-library-empty-add-folder = Lisää kansio
ui-library-empty-import-rekordbox = rekordbox-kirjasto
ui-library-empty-import-mixxx = Mixxx-kirjasto
# The progress bar while adding source folders: running, done, failed, then its steps.
ui-library-add-folders-progress = Ladataan musiikkikirjastoa...
ui-library-add-folders-progress-done = Musiikkikirjasto ladattu
ui-library-add-folders-progress-failed = Musiikkikirjaston lataaminen epäonnistui
ui-library-add-folders-indexing = Luetteloidaan uusia tiedostoja...
ui-library-add-folders-building = Muodostetaan kappaleluetteloa...
ui-library-add-folders-refreshing = Päivitetään soittolistoja...
# Asked before removing a source folder: the dialog's title, its text and its button.
# $path: the folder.
ui-library-remove-folder-title = Poista lähdekansio
ui-library-remove-folder-confirm = Poistetaanko lähdekansio?

    { $path }

    Kaikki tämän kansion kappaleet poistetaan kirjastosta ja paikallisilta soittolistoilta. Kappale säilyy, jos se on myös toisessa lähdekansiossa, siitä on identtinen kopio muualla kirjastossa, se kuuluu rekordbox- tai Mixxx-kirjastoosi tai se on tuodulla M3U-soittolistalla.

    Jos lisäät kansion uudelleen kuukauden sisällä, sen muuttumattomat kappaleet palaavat analyyseineen, cue-pisteineen ja soittolistapaikkoineen.

# Importing the tracks of rekordbox's desktop library (master.db) or of Mixxx's library:
# the status line and the progress bar while it runs, and the status line when it fails.
# $error: the backend's message.
ui-library-import-rekordbox-starting = Tuodaan työpöytäsovelluksen kirjastosta...
ui-library-import-rekordbox-failed = Työpöytäsovelluksen kirjaston tuonti epäonnistui: { $error }
ui-library-import-mixxx-starting = Tuodaan Mixxx-kirjastosta...
ui-library-import-mixxx-failed = Mixxx-kirjaston tuonti epäonnistui: { $error }

## ui-playlist

ui-playlist-analyze-missing = Analysoi puuttuvat kappaleet
ui-playlist-delete-playlist = Poista soittolista
ui-playlist-export = Kopioi USB-tikulle
ui-playlist-export-space-tooltip = Kopioitavaan kokoon sisältyvät myös analyysitiedostot ja kansikuvat, joten se voi olla otsikon äänitiedostokokoa suurempi
ui-playlist-export-status = Ei vielä kopioitu tikulle.
ui-playlist-format-warning-tooltip = Noudattaa USB-sivun Äänimuodot-asetusta. Vain häviöttömiä kappaleita sekä OGG- ja Opus-kappaleita voi muuntaa.
ui-playlist-name-placeholder = Soittolistan nimi...
ui-playlist-rename-aria-label = Nimeä soittolista uudelleen
ui-playlist-rename-tooltip = Nimeä soittolista uudelleen (tai kaksoisklikkaa nimeä)
ui-playlist-search-placeholder = Hae soittolistan kappaleista
ui-playlist-title = Soittolista
# The tooltip of the active playlist (the one tracks are added to) in the sidebar.
ui-playlist-active-tooltip = Aktiivinen soittolista
# The status line when there's no active playlist to add tracks to.
ui-playlist-none-active = Luo ja aktivoi ensin soittolista
# After the title, for a playlist imported from another library. $library: rekordbox or Mixxx.
ui-playlist-imported-from = · Tuotu kirjastosta { $library }
# Status lines when an action fails. $error: the backend's message.
ui-playlist-export-failed = Tikulle kopiointi epäonnistui: { $error }
# Stands in for $error above when the failure has no message.
ui-playlist-export-failed-unknown = tuntematon virhe
ui-playlist-track-order-still-loading = Kappalejärjestystä ei tallennettu: luettelo latautui vielä. Yritä uudelleen.
# Creating a playlist: the status line without a name, then the progress bar (running, done,
# failed) and its steps.
ui-playlist-name-required = Anna soittolistalle nimi
ui-playlist-create-progress = Luodaan soittolistaa...
ui-playlist-create-progress-done = Soittolista luotu
ui-playlist-create-progress-failed = Soittolistan luominen epäonnistui
ui-playlist-create-saving = Tallennetaan soittolistaa...
# Asked before deleting a playlist: the dialog's title and its button.
ui-playlist-delete-title = Poista sovelluksen soittolista
# The Update playlist button (playlist header): its label, its aria label, the
# confirm dialog's title and button, and the progress bar's texts.
ui-playlist-update-from-file = Päivitä soittolista
ui-playlist-update-aria-label = Päivitä soittolista M3U-tiedostosta
ui-playlist-update-title = Päivitä soittolista
ui-playlist-update-confirm-label = Päivitä
ui-playlist-update-progress = Päivitetään soittolistaa...
ui-playlist-update-progress-done = Soittolista päivitetty
ui-playlist-update-progress-failed = Soittolistan päivittäminen epäonnistui
ui-playlist-update-starting = Luetaan soittolistatiedostoa...
# Adding tracks to a playlist: the progress bar (done, failed; while running, ui-playlist-add-adding)
# and its steps, and the status line when none of the tracks could be found or none is ticked.
ui-playlist-add-progress-done = Kappaleet lisätty
ui-playlist-add-progress-failed = Kappaleiden lisääminen epäonnistui
ui-playlist-add-resolving = Selvitetään kappaleita...
ui-playlist-add-adding = Lisätään kappaleita...
ui-playlist-add-refreshing = Päivitetään soittolistaa...
ui-playlist-add-none-resolved = Lisättäviä tuotujen kappaleiden tunnisteita ei löytynyt
ui-playlist-add-select-first = Valitse vähintään yksi lisättävä kappale
# An empty playlist: its heading and the buttons that lead to tracks to add.
ui-playlist-empty-heading = Lisää kappaleita selaamalla kirjastoa tai USB-tikkua

## import-conflicts

# After a rekordbox / Mixxx import: tracks whose values differ from the
# library's were kept as they are, and the user picks a side. $library:
# rekordbox or Mixxx.
import-conflicts-title = Eri kappaletietoja kirjastossa { $library }
# $library: rekordbox or Mixxx. $count: tracks that differ.
import-conflicts-message = Kirjastossa { $library } on { $count } kappaleelle eri cue-pisteet, BPM, sävellaji tai beatgrid kuin omassa kirjastossasi.
# The button that replaces the tracks' values. $library: rekordbox or Mixxx.
import-conflicts-use = Käytä kirjaston { $library } tietoja
# What differs, listed after each track's name.
import-conflicts-field-cues = cue-pisteet
import-conflicts-field-bpm = BPM
import-conflicts-field-key = sävel
import-conflicts-field-grid = beatgrid
# The status line after "Use …". $count: tracks replaced. $library: rekordbox or Mixxx.
import-conflicts-applied = Otettu { $count } kappaleen cue-pisteet, BPM, sävellaji ja beatgrid kirjastosta { $library }
# The button that keeps the library's values.
ui-import-conflicts-keep = Säilytä oman kirjaston tiedot
ui-import-conflicts-list-aria-label = Kappaleet, joiden tiedot eroavat

## ui-playlist-import

ui-playlist-import-intro = Jokainen tuodaan uutena soittolistana. Kirjastosta puuttuvat kappaleet tuodaan samalla. M3U-soittolistatiedostot toimivat ilman kirjastoa.
# The import button with more than one list ticked. $count: how many.
ui-playlist-import-ok-count = Tuo { $count }
# A library's list of playlists. $library: rekordbox or Mixxx.
ui-playlist-import-column-aria-label = Kirjaston { $library } listat
ui-playlist-import-title = Tuo soittolistoja
# The dialog's other source: M3U files, with no library involved.
ui-playlist-import-m3u-heading = Tai tuo M3U-soittolistatiedostoja
ui-playlist-import-m3u-files = Valitse soittolistatiedostot…
ui-playlist-import-m3u-folder = Valitse soittolistakansio…
# The dialog's groups of lists in each library's column.
ui-playlist-import-group-playlists = Soittolistat
ui-playlist-import-group-crates = Crates
ui-playlist-import-group-history = Historia
# The tick box on a group heading that ticks every list in that group. $group: Playlists, Crates or History.
ui-playlist-import-group-select-all = Valitse kaikki: { $group }
# The status line when no library has a list with tracks.
ui-playlist-import-none-found = Kappaleita sisältäviä soittolistoja ei löytynyt
# The progress bar while importing one list (running, done, failed), then its first step.
# $library: rekordbox or Mixxx. $name: the list's name.
ui-playlist-import-one-progress = Tuodaan soittolistaa kirjastosta { $library }...
ui-playlist-import-one-progress-done = Soittolista tuotu kirjastosta { $library }
ui-playlist-import-one-progress-failed = Soittolistan tuonti kirjastosta { $library } epäonnistui
ui-playlist-import-one-starting = Tuodaan soittolistaa { $name }...
# The M3U rows' progress: the files (or the folder's) are read first.
ui-playlist-import-m3u-progress = Tuodaan soittolistoja...
ui-playlist-import-m3u-progress-done = Soittolistat tuotu
ui-playlist-import-m3u-progress-failed = Soittolistojen tuonti epäonnistui
ui-playlist-import-m3u-starting = Luetaan valittuja soittolistoja...
# The same for several lists. $count: how many.
ui-playlist-import-many-progress = { $count ->
    [one] Tuodaan { $count } soittolista...
   *[other] Tuodaan { $count } soittolistaa...
}
ui-playlist-import-many-progress-done = { $count ->
    [one] Tuotu { $count } soittolista
   *[other] Tuotu { $count } soittolistaa
}
ui-playlist-import-many-progress-failed = { $count } soittolistan tuonti epäonnistui
ui-playlist-import-many-starting = Tuodaan soittolistoja...

## ui-playback

# The status line while playback is paused.
ui-playback-paused = Tauolla
# The status line when the track to play is in neither the library nor the selected USB.
ui-playback-not-found = Toisto ei onnistu: kappaletta ei löydy kirjastosta eikä valitulta USB-tikulta.
# The status line when playback fails and the player gave no message.
ui-playback-failed-no-message = Toisto epäonnistui

## ui-startup

# The status line when the app couldn't start. $error: why.
ui-startup-init-failed = Alustus epäonnistui: { $error }
# The progress bar while the first lists load: running, done, failed, then its steps.
ui-startup-progress = Alustetaan...
ui-startup-progress-done = Alustus valmis
ui-startup-progress-failed = Alustus epäonnistui

## ui-update

# The settings update line after the in-app install failed. $version: the version it tried.
ui-update-install-failed = Version { $version } asennus epäonnistui.

## ui-rating

ui-rating-1-star-aria-label = 1 tähti
ui-rating-2-stars-aria-label = 2 tähteä
ui-rating-3-stars-aria-label = 3 tähteä
ui-rating-4-stars-aria-label = 4 tähteä
ui-rating-5-stars-aria-label = 5 tähteä
ui-rating-tooltip = Arvioi klikkaamalla tähteä. Poista arvio klikkaamalla samaa tähteä uudelleen.

## ui-selection-bar

# The selection bar's count of ticked tracks, on every track list.
# $count: how many tracks are ticked.
ui-selection-bar-count = { $count } valittu

ui-selection-bar-add-to = Lisää…
ui-selection-bar-add-to-target = Lisää soittolistaan
ui-selection-bar-add-to-tooltip = Valitse yksi tai useampi soittolista, johon valitut kappaleet lisätään
# The tooltip of "+ Add to" the active playlist. $playlist: its name.
ui-selection-bar-add-tooltip = Lisää valitut kappaleet soittolistaan { $playlist }
# Selecting every track of the list: the progress bar (running, done, failed) and its step.
ui-selection-bar-select-all-progress = Valitaan kaikki hakua vastaavat kappaleet...
ui-selection-bar-select-all-progress-done = Kaikki hakua vastaavat kappaleet valittu
ui-selection-bar-select-all-progress-failed = Kaikkien hakua vastaavien kappaleiden valinta epäonnistui
ui-selection-bar-enumerating = Luetteloidaan kappaleita...
ui-selection-bar-clear-selection = Tyhjennä valinta
ui-selection-bar-convert = Muunna…
ui-selection-bar-convert-tooltip = Luo valituista häviöttömistä kappaleista sekä OGG- ja Opus-kappaleista AIFF-, WAV- tai MP3-tiedostot soittimille, jotka eivät lue FLAC-, ALAC-, OGG- tai Opus-muotoa, tai poista muunnetut tiedostot
ui-selection-bar-count-none = 0 valittu
ui-selection-bar-edit-details = Muokkaa tietoja…
ui-selection-bar-edit-short = Muokkaa…
ui-selection-bar-edit-tooltip = Muokkaa valittujen kappaleiden genreä, julkaisupäivää, arviota ja väriä
ui-selection-bar-hint-library = Valitse kappaleita. Voit lisätä niitä soittolistoille, analysoida uudelleen, muuntaa tai muokata.
ui-selection-bar-hint-playlist = Valitse kappaleita. Voit lisätä niitä soittolistoille, poistaa tältä listalta, analysoida uudelleen, muuntaa tai muokata.
ui-selection-bar-hint-usb = Valitse kappaleita. Voit lisätä niitä soittolistalle tai muokata niiden tietoja.
ui-selection-bar-reanalyze-tooltip = Analysoi valittujen kappaleiden aaltomuoto, BPM, sävellaji ja ensimmäinen isku uudelleen. Korvaa tuodut tai muokatut arvot. Cue-pisteet säilyvät.
ui-selection-bar-remove-tooltip = Poista valitut kappaleet tältä soittolistalta (ne säilyvät kirjastossa)

## ui-settings

ui-settings-accent-pick = Valitse korostusväri
ui-settings-accent-reset = Palauta
ui-settings-analysis = Analyysi
ui-settings-analysis-engine-stratum = Stratum (sisäänrakennettu)
ui-settings-background-tint = Taustan sävy
ui-settings-backup-before-export = Varmuuskopioi PDB ja eDB ennen tikulle kopiointia
ui-settings-backup-before-export-hint = Kopioi PDB:n ja eDB:n ennen jokaista tikulle kopiointia aikaleimattuun varmuuskopiokansioon alkuperäisten viereen.
ui-settings-backups-to-keep = Säilytettävät varmuuskopiot tiedostoa kohti
ui-settings-backups-to-keep-hint = Uusin varmuuskopio säilyy aina USB-tikulla. Vanhempia säilytetään tällä tietokoneella enintään tämä määrä, ja ylimääräiset poistetaan.
ui-settings-bpm-engine = BPM-moottori
ui-settings-bpm-range = BPM-alue
ui-settings-close-aria-label = Sulje asetukset
ui-settings-corners = Kulmat
ui-settings-corners-rounded = Pyöristetyt
ui-settings-corners-square = Suorat
ui-settings-corners-subtle = Hieman pyöristetyt
ui-settings-essentia-download = Lataa noin 5 MB
# The Essentia row's status.
ui-settings-essentia-ready = ✓ Essentia valmis
ui-settings-essentia-downloading = Ladataan...
ui-settings-essentia-not-installed = Essentian tiedostoja ei ole asennettu
# $error: why the download failed.
ui-settings-essentia-download-failed = Lataaminen epäonnistui: { $error }
# The progress bar while Essentia downloads.
ui-settings-essentia-downloading-progress = Ladataan Essentiaa...
# Status lines after installing or removing Essentia.
ui-settings-essentia-installed = Essentia asennettu
ui-settings-essentia-removed = Essentia poistettu
# Status lines after the export checkboxes change.
ui-settings-export-backup-enabled = Varmuuskopiointi ennen tikulle kopiointia: käytössä
ui-settings-export-backup-disabled = Varmuuskopiointi ennen tikulle kopiointia: pois käytöstä
# Status lines after a setting changes. $value: the backups kept. $range: the BPM range, such as 70-180.
ui-settings-backup-retention-saved = Säilytettävät varmuuskopiot tiedostoa kohti: { $value }
ui-settings-bpm-range-saved = Analyysin BPM-alue: { $range }
# $notation: ui-settings-key-notation-camelot or -classic.
ui-settings-key-notation-saved = Sävellajin merkintätapa: { $notation }
ui-settings-key-notation-failed = Sävellajin merkintätavan tallennus epäonnistui
# $engine: ui-settings-analysis-engine-stratum, or Essentia. The -changed ones are the Event Log entries.
ui-settings-bpm-engine-saved = BPM-moottori: { $engine }
ui-settings-bpm-engine-changed = BPM-moottoriksi vaihdettu { $engine }
ui-settings-key-engine-saved = Sävellajimoottori: { $engine }
ui-settings-key-engine-changed = Sävellajimoottoriksi vaihdettu { $engine }
# The app's version in the settings header. $version: the version.
ui-settings-version = Versio { $version }
# Stands in for $version above outside the desktop app.
ui-settings-version-not-set = Ei asetettu
ui-settings-export = Tikulle kopiointi
ui-settings-general = Yleiset
ui-settings-get-node-js = Hanki Node.js
ui-settings-key-engine = Sävellajimoottori
ui-settings-key-notation = Sävellajin merkintätapa
ui-settings-key-notation-camelot = Camelot (8A)
ui-settings-key-notation-classic = Perinteinen (Am)
ui-settings-node-js-missing = Node.js:ää ei löytynyt —
ui-settings-sync-mode = Synkronointitila
ui-settings-sync-mode-additive = Lisäävä soittolistan päivitys
ui-settings-sync-mode-additive-hint = Lisää puuttuvat kappaleet USB-tikun samannimisiin soittolistoihin ja säilyttää tikulla jo olevat kappaleet.
ui-settings-sync-mode-mirror = Peilaava soittolistan päivitys (täsmällinen vastaavuus)
ui-settings-sync-mode-mirror-hint = USB-tikun samannimiset soittolistat kirjoitetaan vastaamaan täsmälleen sovelluksen soittolistaa. Vanhat kappaleet poistuvat soittolistalta.
ui-settings-theme = Teema
ui-settings-theme-auto = Automaattinen
ui-settings-theme-dark = Tumma
ui-settings-theme-light = Vaalea
ui-settings-transcode-folder-change = Vaihda…
ui-settings-transcode-folder-default-tag = Oletuskansio
ui-settings-transcode-folder-hint = Kansio, johon Muunna-toiminto tallentaa luomansa AIFF-, WAV- ja MP3-tiedostot. Pidä se musiikkikansioiden ulkopuolella, jotta muut musiikkisovellukset eivät näytä kappaleita kahdesti. Kansion vaihto koskee vain uusia tiedostoja.
ui-settings-transcode-folder-reset = Käytä oletusta
ui-settings-transcodes = Muunnetut tiedostot
ui-settings-update-check = Tarkista päivitykset
ui-settings-update-release-link = Mitä uutta ↗

## ui-sidebar

ui-sidebar-collapse = Pienennä sivupalkki
ui-sidebar-donate = Lahjoita
ui-sidebar-donate-tooltip = Tue sovellusta lahjoittamalla
ui-sidebar-export-playlists = Kopioi soittolistoja…
ui-sidebar-export-playlists-tooltip = Kopioi useita soittolistoja USB-tikulle kerralla
ui-sidebar-expand = Laajenna sivupalkki
ui-sidebar-folder-delete = Poista kansio
ui-sidebar-folder-delete-title = Poista kansio
ui-sidebar-folder-name-placeholder = Kansion nimi
ui-sidebar-folder-new-playlist = Uusi soittolista tähän kansioon
ui-sidebar-folder-rename = Nimeä kansio uudelleen
ui-sidebar-history = Historia
ui-sidebar-import-playlist-aria-label = Tuo soittolistoja
ui-sidebar-import-playlist-tooltip = Tuo soittolistoja rekordboxista, Mixxxistä tai M3U-tiedostosta
ui-sidebar-library = Kirjasto
ui-sidebar-manage = Hallinta
ui-sidebar-nav-aria-label = Sovelluksen osiot
ui-sidebar-new-folder = Uusi kansio valitun kansion sisään
ui-sidebar-new-playlist = Uusi soittolista valitun kansion sisään
ui-sidebar-player-menu = Soittimen valikko
ui-sidebar-playlists = Soittolistat
ui-sidebar-resizer-tooltip = Muuta kokoa raahaamalla · palauta kaksoisklikkaamalla
ui-sidebar-website = Verkkosivusto

## ui-track-detail

ui-track-detail-add-cue = + Hot cue
ui-track-detail-add-memory-cue-aria-label = Lisää memory cue
ui-track-detail-add-memory-cue-tooltip = Lisää memory cue toistokohtaan (M)
ui-track-detail-beat-grid = Beatgrid
ui-track-detail-bpm = BPM
ui-track-detail-bpm-double-tooltip = Kaksinkertaista BPM (analyysi tunnisti puolen tempon)
ui-track-detail-bpm-half-tooltip = Puolita BPM (analyysi tunnisti kaksinkertaisen tempon)
ui-track-detail-bpm-minus-tooltip = −0,01 BPM
# The BPM field of a track whose beat grid changes tempo within it: the field
# holds the average, this says what the grid runs at. $min, $max: its lowest and
# highest BPM.
ui-track-detail-bpm-range = Beatgrid { $min }–{ $max } BPM: tempo vaihtelee, yllä oleva BPM on keskiarvo
ui-track-detail-bpm-plus-tooltip = +0,01 BPM
ui-track-detail-close-aria-label = Sulje
ui-track-detail-cues = Cue-pisteet
ui-track-detail-delete-cue-aria-label = Poista cue-piste
ui-track-detail-delete-memory-cue-aria-label = Poista memory cue
ui-track-detail-first-beat = Ensimmäinen isku
ui-track-detail-first-beat-at-playhead-aria-label = Aseta ensimmäinen isku toistokohtaan
ui-track-detail-first-beat-at-playhead-tooltip = Aseta ensimmäinen isku toistokohtaan (B)
ui-track-detail-first-beat-minus-tooltip = Yksi isku taaksepäin
ui-track-detail-first-beat-plus-tooltip = Yksi isku eteenpäin
ui-track-detail-follow-grid-aria-label = Cue-pisteet seuraavat beatgridiä
ui-track-detail-follow-grid-tooltip = Cue-pisteet seuraavat beatgridiä: BPM:n tai ensimmäisen iskun muutos siirtää kaikkia cue-pisteitä niin, että ne pysyvät samoilla iskuilla. Kun asetus on pois päältä, cue-pisteet pysyvät samoissa kohdissa ääntä kuten rekordboxissa.
ui-track-detail-genre-tooltip = Genre: kirjoita tai valitse kirjastossa jo oleva genre
ui-track-detail-grid-level-tooltip = Kuinka voimakkaasti beatgrid näkyy aaltomuodon päällä
ui-track-detail-jump = Hyppy
ui-track-detail-jump-1-bar = 1 tahti
ui-track-detail-jump-2-bars = 2 tahtia
ui-track-detail-jump-4-bars = 4 tahtia
ui-track-detail-jump-8-bars = 8 tahtia
ui-track-detail-jump-16-bars = 16 tahtia
ui-track-detail-jump-32-bars = 32 tahtia
ui-track-detail-jump-amount-aria-label = Hypyn pituus
ui-track-detail-jump-start = Siirry alkuun (Home)
ui-track-detail-jump-back = Siirry taaksepäin (Alt+←)
ui-track-detail-jump-forward = Siirry eteenpäin (Alt+→)
ui-track-detail-jump-end = Siirry loppuun (End)
ui-track-detail-key = Sävel
ui-track-detail-key-minus-tooltip = Edellinen sävel
ui-track-detail-key-plus-tooltip = Seuraava sävel
ui-track-detail-memory-cue-badge = memory cue
ui-track-detail-memory-cue-colour-aria-label = Memory cuen väri
ui-track-detail-memory-cue-only-tooltip = Vain memory cue (ei hot cueta)
ui-track-detail-memory-cues = Memory cuet:
ui-track-detail-metronome-aria-label = Metronomi
ui-track-detail-metronome-mix = Miksaus
ui-track-detail-metronome-mix-tooltip = Metronomin miksaus: vasemmalla korostuu musiikki, oikealla klikkaukset. Keskellä molemmat soivat täydellä tasolla.
ui-track-detail-metronome-tooltip = Metronomi: klikkaus jokaisella iskulla toiston aikana auttaa kuulemaan, onko beatgrid kohdallaan (T)
ui-track-detail-ms = ms
ui-track-detail-name-placeholder = Nimi
ui-track-detail-next-memory-cue = Seuraava memory cue
ui-track-detail-overview-aria-label = Koko kappale: siirrä näkymää klikkaamalla tai raahaamalla
ui-track-detail-play-from-cue-aria-label = Toista tästä cue-pisteestä
ui-track-detail-play-from-memory-cue-aria-label = Toista tästä memory cuesta
ui-track-detail-playback-start = Toiston alku
ui-track-detail-previous-memory-cue = Edellinen memory cue
ui-track-detail-quantize = Q
ui-track-detail-quantize-tooltip = Kvantisointi: uudet ja siirretyt cue-pisteet kohdistuvat lähimpään iskuun (pidä Shift pohjassa sijoittaaksesi vapaasti). Toiston aikana lisätty cue-piste kohdistuu, vaikka Q ei ole päällä (Q)
ui-track-detail-redo = Tee uudelleen
ui-track-detail-redo-tooltip = Tee uudelleen (Ctrl+Shift+Z tai Ctrl+Y)
ui-track-detail-release-date-tooltip = Julkaisupäivä: VVVV-KK-PP, VVVV-KK tai VVVV (pelkkä kuukausi tai vuosi täydennetään tikulle kopioitaessa). Jätä tyhjäksi, jos päivää ei ole.
ui-track-detail-reveal-aria-label = Näytä kansiossa
ui-track-detail-shortcuts-tooltip = Pikanäppäimet ja eleet
ui-track-detail-shortcuts-button = Pikanäppäimet
ui-track-detail-shortcuts-title = Cue-editorin pikanäppäimet
ui-track-detail-shortcuts-group-waveform = Aaltomuoto ja eleet
ui-track-detail-shortcuts-group-playback = Toisto
ui-track-detail-shortcuts-group-editing = Muokkaus
ui-track-detail-shortcuts-waveform-click = Klikkaus: siirrä toistokohta siihen
ui-track-detail-shortcuts-waveform-drag = Raahaa toistokohtaa tai aaltomuotoa: selaa kappaletta
ui-track-detail-shortcuts-waveform-double-click = Kaksoisklikkaus: lisää cue-piste siihen
ui-track-detail-shortcuts-waveform-scroll = Vieritys: zoomaus
ui-track-detail-shortcuts-overview-drag = Raahaa yleisnäkymän nauhaa: siirry
ui-track-detail-shortcuts-cue-marker-drag = Raahaa cue-merkkiä: siirrä cue-pistettä (Shift: vapaa)
ui-track-detail-shortcuts-cue-marker-click = Klikkaa cue-merkkiä: toista cue-pisteestä
ui-track-detail-shortcuts-add-cue = Lisää hot cue toistokohtaan (Shift: vapaa)
ui-track-detail-shortcuts-add-memory-cue = Lisää memory cue toistokohtaan (Shift: vapaa)
ui-track-detail-shortcuts-play-hot-cue-number = Toista hot cue 1–8
ui-track-detail-shortcuts-play-hot-cue-pad = Toista hot cue F1–F8 (tyhjä painike: lisää cue)
ui-track-detail-shortcuts-nudge-cue = Siirrä valittua cue-pistettä yksi isku
ui-track-detail-shortcuts-nudge-cue-fine = Siirrä valittua cue-pistettä 10 ms
ui-track-detail-shortcuts-delete-cue = Poista valittu cue-piste
ui-track-detail-shortcuts-play-pause = Toista / tauko
ui-track-detail-shortcuts-seek-jump = Siirrä toistokohtaa hypyn verran
ui-track-detail-shortcuts-jump-amount = Pidennä / lyhennä hyppyä
ui-track-detail-shortcuts-seek-edge = Siirry alkuun tai loppuun
ui-track-detail-shortcuts-quantize = Kvantisointi päälle tai pois
ui-track-detail-shortcuts-metronome = Metronomi päälle tai pois
ui-track-detail-shortcuts-first-beat = Ensimmäinen isku toistokohtaan
ui-track-detail-shortcuts-save-next-track = Tallenna ja avaa edellinen / seuraava kappale
ui-track-detail-start = Toisto alkaa kohdasta
ui-track-detail-start-first-cue = Ensimmäinen cue-piste
ui-track-detail-start-first-cue-tooltip = CDJ avaa kappaleen ensimmäisestä cue-pisteestä: cue A:sta tai sitä edeltävästä memory cuesta
ui-track-detail-start-note = Ei vielä cue-pisteitä: CDJ aloittaa ensimmäisestä äänestä
ui-track-detail-title = Cue-pisteet
ui-track-detail-undo = Kumoa
ui-track-detail-undo-tooltip = Kumoa (Ctrl+Z)
ui-track-detail-zoom-fit = Sovita
ui-track-detail-zoom-fit-tooltip = Sovita koko kappale
ui-track-detail-zoom-in = Lähennä
ui-track-detail-zoom-out = Loitonna
# The play button's label and tooltip while playing.
ui-track-detail-pause = Tauko
# A cue marker's tooltip on the waveform. $time: the cue's position (m:ss.mmm).
ui-track-detail-marker-playback-start-tooltip = Toiston alku · { $time }
ui-track-detail-marker-memory-cue-tooltip = Memory cue · { $time }
# A named memory cue's marker. $name: the name the user gave it; $time: its position.
ui-track-detail-marker-memory-cue-named-tooltip = Memory cue · { $name } · { $time }
# A hot cue's marker. $cue: the cue's letter (A to H); $time: its position.
ui-track-detail-marker-hot-cue-tooltip = { $cue } · { $time }
# A hot cue's colour button. $cue: the cue's letter (A to H).
ui-track-detail-cue-colour-aria-label = Cue-pisteen { $cue } väri
# "Playback starts at": the button that adds a start marker on the first beat, and its tooltip.
ui-track-detail-start-first-beat-tooltip = Lisää ensimmäiselle iskulle ▶ memory cuen (ei hot cueta), jotta CDJ avaa kappaleen siitä cue A:n sijaan
# The same button once the start marker is moved off the first beat, and its tooltip.
ui-track-detail-start-marker = Aloitusmerkki
ui-track-detail-start-marker-tooltip = CDJ avaa kappaleen asettamastasi ▶ aloitusmerkistä. Siirrä sitä raahaamalla aaltomuodon päällä.
# Beside the zoom buttons when the view shows the whole track.
ui-track-detail-whole-track = Koko kappale
# The Show in folder button's tooltip. $path: the track's file.
ui-track-detail-reveal-tooltip = Näytä kansiossa: { $path }
# The status line when Show in folder fails. $error: the error's message.
ui-track-detail-reveal-failed = Tiedoston näyttäminen epäonnistui: { $error }
# Status lines when the cue editor can't open.
ui-track-detail-connect-usb-first = Kytke kappaleen sisältävä USB-tikku ennen cue-pisteiden muokkaamista.
ui-track-detail-analyze-first = Analysoi kappale ennen cue-pisteiden muokkaamista.
# $error: the backend's message.
ui-track-detail-open-failed = Cue-editorin avaaminen epäonnistui: { $error }
# The status line while a USB save waits for another USB job.
ui-track-detail-waiting-for-usb-job = Odotetaan USB-tikun käynnissä olevan työn valmistumista ennen cue-pisteiden tallennusta...
# The save wrote, but the device's cue list read back without these memory cues.
# $count: how many are missing; $positions: where, m:ss.mmm, comma separated.
ui-track-detail-usb-cue-verification-failed = { $count ->
    [one] Tallennettu, mutta { $count } memory cue puuttuu laitteelta tallennuksen jälkeen ({ $positions }). Editori jää auki: tallenna uudelleen tai kopioi cue-pisteet talteen ennen sulkemista.
   *[other] Tallennettu, mutta { $count } memory cueta puuttuu laitteelta tallennuksen jälkeen ({ $positions }). Editori jää auki: tallenna uudelleen tai kopioi cue-pisteet talteen ennen sulkemista.
}
# Status lines when a cue can't be added: all hot cue pads are taken, or a cue is at that spot.
ui-track-detail-max-cues = Enintään 8 cue-pistettä.
ui-track-detail-cue-already-there = Tässä on jo cue-piste.

## ui-track-columns

# The column editor: the button in every track list's last header cell, and its dialog. The
# layout is one for every track list.
ui-track-columns-button-tooltip = Näytä, piilota ja järjestä sarakkeita
# The button's tooltip while a USB playlist's order is being edited.
ui-track-columns-blocked-order-edit = Tallenna tai peruuta järjestyksen muokkaus ennen sarakkeiden muuttamista
ui-track-columns-title = Sarakkeet
ui-track-columns-intro = Valitse näytettävät sarakkeet ja järjestä ne raahaamalla. Kaikki kappaleluettelot käyttävät tätä asettelua.
ui-track-columns-reset = Palauta oletus
ui-track-columns-done = Valmis

## ui-track-row

ui-track-row-edit-cues-aria-label = Cue-pisteet ja beatgrid
ui-track-row-empty = Ei kappaleita saatavilla.
ui-track-row-stop = Pysäytä
ui-track-row-analyze = Analysoi
# The Analyze and Reanalyze buttons' tooltips.
ui-track-row-analyze-tooltip = Lisää puuttuva aaltomuoto, BPM, sävellaji ja ensimmäinen isku. Muokkaamasi tai tuomasi BPM- ja sävellajitiedot säilyvät.
ui-track-row-reanalyze-tooltip = Analysoi aaltomuoto, BPM, sävellaji ja ensimmäinen isku uudelleen. Korvaa tuodut tai muokatut arvot. Cue-pisteet säilyvät.
# The cue editor button's tooltip: enabled, and before the track is analyzed.
ui-track-row-edit-cues-tooltip = Muokkaa cue-pisteitä ja beatgridiä
ui-track-row-edit-cues-analyze-first-tooltip = Analysoi kappale ensin
# The BPM pill of a track whose beat grid changes tempo within it; the pill
# shows the range and the track's BPM (the average) is what exports carry.
# $min, $max: the grid's lowest and highest BPM.
ui-track-row-bpm-variable-tooltip = Kappaleen tempo vaihtelee: beatgrid on välillä { $min }–{ $max } BPM. Tikulle kopiointia varten tallennettu BPM on keskiarvo.
# The row's "+" button. $playlist: the active playlist's name.
ui-track-row-add-to-tooltip = Lisää soittolistaan { $playlist }
ui-track-row-add-no-playlist-tooltip = Luo ja aktivoi ensin soittolista ja lisää sitten kappaleita.
# The row's remove button in a playlist. $playlist: the playlist's name.
ui-track-row-remove-from-tooltip = Poista soittolistasta { $playlist }
ui-track-row-waveform-preview-aria-label = aaltomuodon esikatselu

## ui-track-table

ui-track-table-album = Albumi
ui-track-table-bit-depth = Bittit
ui-track-table-bpm = BPM
ui-track-table-color = Väri
ui-track-table-fmt = Muoto
ui-track-table-genre = Genre
ui-track-table-key = Sävel
ui-track-table-length = Kesto
ui-track-table-library-tracks-aria-label = Kirjaston kappaleet
ui-track-table-playlist-tracks-aria-label = Soittolistan kappaleet
ui-track-table-rating = Arvio
ui-track-table-sample-rate = kHz
ui-track-table-select-all-aria-label = Valitse kaikki
ui-track-table-sort-hint = järjestetty →
# The Track column's label while the list is sorted by artist, then by title.
ui-track-table-sort-artist = Artisti
ui-track-table-sort-title = Nimi
ui-track-table-total-time = Yhteiskesto: 0:00
ui-track-table-track = Kappale
ui-track-table-usb-history-tracks-aria-label = USB-tikun historian kappaleet
ui-track-table-usb-playlist-tracks-aria-label = USB-tikun soittolistan kappaleet
ui-track-table-year = Vuosi

# The status line when a row's stop fails. $error: the error's message.
ui-track-table-stop-failed = Pysäytys epäonnistui: { $error }

## ui-tracklist-export

ui-tracklist-export-estimated-note = Ajat arvioidaan laskemalla kappaleiden kestot yhteen soittojärjestyksessä. CDJ-soittimet eivät tallenna USB-tikulle kappalekohtaisia soittoaikoja.
ui-tracklist-export-include-estimated-times = Sisällytä arvioidut ajat
ui-tracklist-export-ok = Tallenna…
ui-tracklist-export-placement = Ajan paikka
ui-tracklist-export-placement-after = Kappaleen jälkeen (Artisti - Nimi - 0:00)
ui-tracklist-export-placement-before = Ennen kappaletta (0:00 Artisti - Nimi)
ui-tracklist-export-start-from = Aloita kappaleesta
ui-tracklist-export-title = Tallenna kappaleluettelo

## ui-usb

# The USB page's accordion holding the USB's own settings (audio formats, Engine DJ library).
ui-usb-settings = USB-tikun asetukset
ui-usb-audio-formats = Äänimuodot
ui-usb-engine-library = Engine DJ -kirjasto
ui-usb-engine-firmware = Engine DJ -versio
ui-usb-engine-firmware-auto = Automaattinen
ui-usb-engine-firmware-new = Engine 4.1 ja uudemmat
ui-usb-engine-firmware-old = Engine 3 tai 4.0
# The section's one checkbox: the players the library is for (product names, kept as they are).
ui-usb-engine-library-players = Denon Prime / Numark Mixstream
ui-usb-backups-tooltip = Näytä, palauta ja poista tämän USB-tikun tietokantojen varmuuskopioita
ui-usb-diag-log-link = → tapahtumaloki
ui-library-copies-tooltip = Kirjaston tiedostojen identtiset kopiot näkyvissä kansioissa: kirjasto käyttää toista tiedostoa. Näytä kopiot tapahtumalokissa klikkaamalla.
ui-usb-drag-to-set-tooltip = Aseta ensisijaisuusjärjestys raahaamalla
ui-usb-edb = eDB
ui-usb-forget-tooltip = Poista tämän USB-tikun tiedot tältä tietokoneelta
ui-usb-health-card = Tarkistus ja korjaus
# The USB health dots' tooltip before diagnostics ran (after, the diagnostics send theirs).
ui-usb-health-unknown = USB-tikun kunto: ei tiedossa
# The USB page with no USB chosen: its heading (its button is ui-usb-select-usb-folder).
ui-usb-empty-heading = Kytke USB-tikku, niin voit selata sitä ja kopioida sille musiikkia
ui-usb-init-hint = Ulkoisen kirjaston kansiorakennetta ei löytynyt.
ui-usb-initialize-usb = Luo USB-tikun kansiorakenne
ui-usb-matched = Vastaavat
ui-usb-pdb = PDB
ui-usb-playlist = Soittolista
ui-usb-re-diagnose = Tarkista USB uudelleen
ui-usb-check-files = Tarkista tiedostot
ui-usb-repair-usb = Korjaa USB
ui-usb-repair-name-title = Nimeä soittolista
ui-usb-recent = Viimeksi käytetyt USB-tikut
ui-usb-repair-technical-details = Tekniset tiedot
ui-usb-root-path = USB-tikkua ei ole valittu
ui-usb-select-usb-folder = Valitse USB-kansio
ui-usb-status = Tila
ui-usb-title = Selaa USB-tikkua

# The status line when the automatic diagnostics after selecting a USB fail.
# $error: why they failed.
ui-usb-auto-diagnostics-failed = Automaattinen tarkistus epäonnistui: { $error }
ui-usb-diagnostics-running = Tarkistetaan USB-tikkua...
ui-usb-check-files-running = Tarkistetaan ääni- ja analyysitiedostoja...
ui-usb-repair-running = Korjataan USB-tikkua...
# The status line while a playlist is exported.
# $name: the playlist's name.
ui-usb-export-running = Kopioidaan soittolistaa { $name } USB-tikulle...
# The status line while the Export playlists page exports. $count: the playlists.
ui-usb-export-playlists-running = { $count ->
    [one] Kopioidaan { $count } soittolista USB-tikulle...
   *[other] Kopioidaan { $count } soittolistaa USB-tikulle...
}
ui-usb-export-starting = Aloitetaan USB-tikulle kopiointia...
# The status line when an export fails and the backend sent no status line of its own.
# $error: why it failed, or ui-usb-export-failed-unknown when nothing says.
ui-usb-export-failed = Kopiointi epäonnistui: { $error }. Lisätiedot ovat tapahtumalokissa.
ui-usb-export-failed-unknown = USB-tikulle kopiointi epäonnistui
# The aria-label of the button that deletes a recent USB.
# $path: the USB's folder.
ui-usb-forget-path-aria-label = Poista { $path }

## ui-usb-history

ui-usb-history-export-tracklist = Tallenna kappaleluettelo tekstitiedostoon
# The status line when a history session's tracks can't be loaded.
# $error: why it failed.
ui-usb-history-load-failed = USB-tikun historian lataaminen epäonnistui: { $error }
ui-usb-history-loading = Ladataan USB-tikun historiaa...
ui-usb-history-search-placeholder = Hae historian kappaleista
ui-usb-history-title = USB-tikun historia

## ui-usb-player-menu

ui-usb-player-menu-add = Lisää →
ui-usb-player-menu-available = Saatavilla (piilotettu)
ui-usb-player-menu-available-aria-label = Saatavilla olevat piilotetut soittimen valikkokohdat
ui-usb-player-menu-background-colour = Taustaväri
ui-usb-player-menu-background-colour-aria-label = Soittimen taustaväri
ui-usb-player-menu-current = Nykyinen soittimen valikko
ui-usb-player-menu-current-aria-label = Nykyiset näkyvät soittimen valikkokohdat
ui-usb-player-menu-down = Siirrä alas
ui-usb-player-menu-loading = Ladataan soittimen valikon asetuksia...
ui-usb-player-menu-remove = ← Poista
ui-usb-player-menu-title = Muokkaa soittimen valikkoa
ui-usb-player-menu-up = Siirrä ylös

## ui-usb-playlists

ui-usb-playlists-compared = Soittolistat verrattu
# The USB playlists page's order edit: its buttons, the tooltips and the leave dialog.
ui-usb-playlists-edit-order = Muokkaa järjestystä
ui-usb-playlists-edit-order-tooltip = Muuta soittolistojen ja niiden kappaleiden järjestystä. Muutokset kirjoitetaan vasta, kun valitset Tallenna järjestys.
ui-usb-playlists-save-order = Tallenna järjestys
ui-usb-playlists-order-edited = Kappalejärjestystä muutettu
ui-usb-playlists-drag-search-active = Tyhjennä haku, jotta voit raahata kappaleita
ui-usb-playlists-leave-title = Tallentamaton järjestys
ui-usb-playlists-leave-message = Tämän USB-tikun soittolistojen uutta järjestystä ei ole vielä tallennettu.
ui-usb-playlists-leave-discard = Hylkää muutokset
ui-usb-playlists-leave-stay = Jää tähän
# The status line when a USB playlist's tracks can't be loaded.
# $error: why it failed.
ui-usb-playlists-load-failed = USB-tikun soittolistan lataaminen epäonnistui: { $error }
ui-usb-playlists-loading = Ladataan USB-tikun soittolistoja...
# The progress bar when reading the USB's playlists fails.
ui-usb-playlists-read-failed = USB-tikun lukeminen epäonnistui
ui-usb-playlists-reading = Luetaan USB-tikun tietokantaa...
ui-usb-playlists-remove-title = Poista USB-tikun soittolista
ui-usb-playlists-search-placeholder = Hae USB-tikun soittolistan kappaleista

## USB autoconnect
ui-usb-disconnected = Irrotettu
usb-autoconnect-other-drive = Toinen USB-levy yhdistettiin.
usb-autoconnect-failed = Valittua USB-levyä ei voitu yhdistää.
usb-autoconnect-disconnected = Valittu USB-levy irrotettiin.

repair-issue-pdb-track-rows = { $count ->
    [one] { $count } PDB-kappalerivillä
   *[other] { $count } PDB-kappalerivillä
} on kaksoisrivi, jaettu tunniste tai rivi orpoutuneella sivulla
repair-fix-pdb-track-rows = Korjaa PDB-kappalerivit
repair-fix-pdb-track-rows-description = { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
} pitää normalisoida ennen tietokantojen yhdistämistä: saman polun kaksoisrivit poistetaan, jaetut kappaletunnisteet tehdään yksilöllisiksi (käyttäen eDB:n content_id:tä kun mahdollista) ja orpoutuneille sivuille jääneet rivit siirretään aktiiviseen kappaletauluun.
repair-outcome-detail-pdb-track-rows = normalisoitu { $count ->
    [one] { $count } kappalerivi
   *[other] { $count } kappaleriviä
}
