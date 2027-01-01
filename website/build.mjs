// Writes the English and Spanish pages. Run: node build.mjs
import { mkdirSync, writeFileSync } from "node:fs";
const REPO = "https://github.com/gitzetazero/kept", SITE = "https://gitzetazero.github.io/kept/";
const logo = `<svg viewBox="0 0 64 64" aria-hidden="true"><rect x="10" y="10" width="14" height="44" rx="3"/><path d="M54 10v44L27 32z"/></svg>`;

const en = {
  lang: "en", other: "es", otherName: "Español", title: "Kept: game clips where you choose what's heard",
  desc: "A free, open source game clipping app for Windows, in development. It records every app's sound separately, so you choose what people hear.",
  skip: "Skip to content", privacy: "Privacy", follow: "Follow on GitHub", try: "Try the sound mixer",
  h1: "Save the moment.<br>Choose what's heard.",
  lead: "Kept is a free, open source game clipping app for Windows. It's still being built, so there's no download yet.",
  demoH: "Your friends don't need to hear everything", demoP: "Kept records each app's sound on its own. Turn one off here and watch it leave the clip.",
  note: "This is a drawing with made-up sound waves. It plays no audio.", apps: ["Game", "Discord", "Spotify", "Microphone"], heard: "In the clip:", none: "Nothing. The clip would be silent.",
  on: "On", off: "Off", mix: "What people hear",
  keyH: "Something happened? Press F8.", keyP: "Kept holds on to the last 30 seconds while you play. Press the key after the moment, not before it, and those seconds become a clip.",
  keyP2: "You can change the key, and the length from 15 seconds to 20 minutes.", before: "30 seconds before", press: "You press F8", saved: "Saved as a clip",
  closeH: "Closed the game too soon?", closeP: "The footage stays for about as long as your clip length after the game closes, so you can still save the ending.",
  qH: "Pick a name, skip the settings", qP: "Four quality presets. All of them save H.264 video in MP4, which nearly every device can play.",
  q: [["Featherweight", "The smallest files."], ["Sweet Spot", "Great quality in small files. Recommended."], ["Showpiece", "Sharper still, in medium files."], ["No Limits", "Maximum quality, whatever the size."]],
  qNote: "In our test with one real 1080p clip, 30 seconds took about 77 MB at a fixed 20 Mbps and 30 to 34 MB with Sweet Spot. Other games will differ.",
  lightH: "Made to stay out of your game's way", lightP: "Your graphics chip does the video encoding, and Kept doesn't add anything to the game itself.",
  light: [["Under 1%", "of the processor while recording"], ["230 to 300 MB", "of memory while recording"], ["About 2 MB", "of memory while waiting for a game"]],
  lightNote: "Measured on one laptop with a Ryzen AI 7 350 and an RTX 5060, at 1080p and 60 fps, with an early version. We haven't measured the effect on frame rate yet.",
  yoursH: "Your clips stay on your PC", yoursP: "No account, ads or tracking. Clips are ordinary video files in a folder you choose, and Kept doesn't upload them.", yoursA: "Read the privacy policy",
  statusH: "What's ready, and what isn't", ready: "Working in our test version", building: "Being built now", later: "Planned",
  readyL: ["Recording games automatically", "Saving with a key", "A separate track for each app, up to 16", "HEVC and AV1 for people who want them"],
  buildingL: ["A window to browse your clips", "Choosing apps, trimming and exporting", "English and Spanish"],
  laterL: ["Automatic clips", "Google Drive, OneDrive and Filen", "Linux and macOS", "Microsoft Store release"],
  faqH: "Questions", faq: [["When can I download it?", "There's no date yet. Follow the GitHub page to hear about the first version."], ["Will it cost anything?", "No. Kept is free and open source under the GPL. The code will go on GitHub later."], ["Can I separate an app in a clip I recorded with something else?", "No. The apps have to be recorded separately from the start, which is what Kept does."], ["Can it separate two people in one Discord call?", "No. Windows gives us sound per app, so everyone in the call shares one track."]],
  foot: "Kept is made by zetazero.", home: "Home",
};
const es = {
  lang: "es", other: "en", otherName: "English", title: "Kept: clips de juegos en los que tú eliges qué se oye",
  desc: "Una app gratuita y de código abierto para guardar clips de juegos en Windows, en desarrollo. Graba el sonido de cada app por separado para que elijas qué se oye.",
  skip: "Saltar al contenido", privacy: "Privacidad", follow: "Seguir en GitHub", try: "Prueba el mezclador",
  h1: "Guarda el momento.<br>Elige qué se oye.",
  lead: "Kept es una app gratuita y de código abierto para guardar clips de juegos en Windows. Aún está en desarrollo, así que todavía no se puede descargar.",
  demoH: "Tus amigos no tienen por qué oírlo todo", demoP: "Kept graba el sonido de cada app por separado. Apaga una aquí y verás cómo desaparece del clip.",
  note: "Es un dibujo con ondas inventadas. No reproduce sonido.", apps: ["Juego", "Discord", "Spotify", "Micrófono"], heard: "En el clip:", none: "Nada. El clip no tendría sonido.",
  on: "Sí", off: "No", mix: "Lo que se oye",
  keyH: "¿Ha pasado algo? Pulsa F8.", keyP: "Kept conserva los últimos 30 segundos mientras juegas. Pulsa la tecla después del momento, no antes, y esos segundos se convierten en un clip.",
  keyP2: "Puedes cambiar la tecla y la duración, de 15 segundos a 20 minutos.", before: "Los 30 segundos anteriores", press: "Pulsas F8", saved: "Guardado como clip",
  closeH: "¿Has cerrado el juego demasiado pronto?", closeP: "Al cerrar el juego, la grabación se conserva más o menos lo que dura uno de tus clips. Aún puedes guardar el final.",
  qH: "Elige un nombre y olvídate de los ajustes", qP: "Cuatro niveles de calidad. Todos guardan vídeo H.264 en MP4, que se reproduce en casi cualquier dispositivo.",
  q: [["Peso Pluma", "Los archivos más pequeños."], ["En su Punto", "Gran calidad en archivos pequeños. Recomendada."], ["De Lujo", "Aún más nítida, en archivos medianos."], ["Sin Frenos", "Máxima calidad, ocupe lo que ocupe."]],
  qNote: "En nuestra prueba con un clip real a 1080p, 30 segundos ocuparon unos 77 MB a 20 Mbps fijos y entre 30 y 34 MB con En su Punto. Con otros juegos variará.",
  lightH: "Hecha para no estorbar a tu juego", lightP: "La tarjeta gráfica se encarga de codificar el vídeo, y Kept no añade nada al propio juego.",
  light: [["Menos del 1 %", "del procesador al grabar"], ["De 230 a 300 MB", "de memoria al grabar"], ["Unos 2 MB", "de memoria mientras espera un juego"]],
  lightNote: "Medido en un portátil con Ryzen AI 7 350 y RTX 5060, a 1080p y 60 fps, con una versión temprana. Aún no hemos medido el efecto en los fotogramas por segundo.",
  yoursH: "Tus clips se quedan en tu PC", yoursP: "Sin cuenta, anuncios ni rastreo. Los clips son archivos de vídeo normales en la carpeta que elijas, y Kept no los sube a ningún sitio.", yoursA: "Leer la política de privacidad",
  statusH: "Qué está listo y qué no", ready: "Funciona en nuestra versión de prueba", building: "Lo estamos haciendo", later: "Previsto",
  readyL: ["Grabar juegos automáticamente", "Guardar con una tecla", "Una pista por app, hasta 16", "HEVC y AV1 para quien los quiera"],
  buildingL: ["Una ventana para ver tus clips", "Elegir apps, recortar y exportar", "Español e inglés"],
  laterL: ["Clips automáticos", "Google Drive, OneDrive y Filen", "Linux y macOS", "Publicación en Microsoft Store"],
  faqH: "Preguntas", faq: [["¿Cuándo podré descargarla?", "Aún no hay fecha. Sigue la página de GitHub para enterarte de la primera versión."], ["¿Costará algo?", "No. Kept es gratuita y de código abierto, con licencia GPL. El código llegará a GitHub más adelante."], ["¿Puedo separar una app en un clip grabado con otro programa?", "No. Las apps tienen que grabarse por separado desde el principio, y eso es lo que hace Kept."], ["¿Puede separar a dos personas de una llamada de Discord?", "No. Windows nos da el sonido por app, así que toda la llamada comparte una pista."]],
  foot: "Kept es un proyecto de zetazero.", home: "Inicio",
};

const policy = {
  en: { h: "Privacy policy", date: "Last updated: 1 January 2027", intro: "Kept is a game clipping app for Windows, published by zetazero. It records your games and sound on your PC. We don't receive your recordings or any other information from the app.", s: [
    ["What Kept records", ["Recording is what the app is for, and it starts by itself when it notices a game in front. While recording, Kept captures:", ["the picture of the game's window, or of your whole main screen if you turn on desktop recording, which is off by default", "the sound of each app that is playing, as separate tracks", "your microphone, which is on by default and can be turned off in the settings"], "To do this, it also checks which window is in front and which programs are running or playing sound. The names of recorded apps are stored in your clips."]],
    ["What is kept, and for how long", ["The latest footage is held in memory, and in temporary files when it gets large. Older footage is continually discarded. After a game closes, the rest is discarded after roughly the length of your longest clip.", "Nothing becomes a clip until you save it. Clips stay until you delete them."]],
    ["Muted apps are still in your clips", ["A saved clip contains a separate track for every app recorded, including apps you can't hear in the main mix. Anyone who gets the original file could listen to them. Check this before sharing a clip, or use the setting that stops an app from ever being recorded."]],
    ["Other people's voices", ["If you're in a call, Kept can record the voices of the people you're talking to. Tell them, and follow the rules where you live about recording and sharing conversations."]],
    ["Where your information is", ["Clips are saved in a folder called Kept inside your Videos folder, unless you choose another one. Settings, your favorites and sound choices, temporary footage and a log are stored in your Windows user folders. The log holds technical messages, which can include game names and where clips were saved."]],
    ["What we collect and share", ["Nothing. Kept has no account, ads, analytics or automatic crash reports, and it doesn't send your information over the internet. We don't sell or share it, because we never have it.", "If a folder you save clips to is synced by another service, such as OneDrive, that service handles those files under its own policy."]],
    ["Your choices", ["You can turn off recording or the microphone, list apps that must never be recorded, and delete your clips, settings and log at any time. Windows also has its own microphone privacy settings. Uninstalling Kept doesn't delete your saved clips."]],
    ["This website and the Microsoft Store", ["This site sets no cookies and has no analytics. It is hosted on GitHub Pages, and GitHub may log visitors' IP addresses for security. See <a href=\"https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement\">GitHub's privacy statement</a>. If you get Kept from the Microsoft Store, Microsoft handles that download under <a href=\"https://privacy.microsoft.com/privacystatement\">its own privacy statement</a>."]],
    ["Changes", ["We plan to add optional uploads to cloud services you choose. This policy will be updated before any feature that sends information off your PC is released. The date at the top shows the latest version."]],
    ["Contact", [`Ask a question by <a href="${REPO}/issues">opening an issue on GitHub</a>. Issues are public, so don't include private information.`]]] },
  es: { h: "Política de privacidad", date: "Última actualización: 1 de enero de 2027", intro: "Kept es una app para guardar clips de juegos en Windows, publicada por zetazero. Graba tus juegos y su sonido en tu PC. No recibimos tus grabaciones ni ningún otro dato de la app.", s: [
    ["Qué graba Kept", ["La app sirve para grabar, y empieza sola cuando detecta un juego en primer plano. Mientras graba, Kept captura:", ["la imagen de la ventana del juego, o de toda la pantalla principal si activas la grabación del escritorio, que viene desactivada", "el sonido de cada app que esté sonando, en pistas separadas", "tu micrófono, que viene activado y puedes desactivar en los ajustes"], "Para ello, también comprueba qué ventana está en primer plano y qué programas están abiertos o sonando. Los nombres de las apps grabadas se guardan en tus clips."]],
    ["Qué se conserva y cuánto tiempo", ["La grabación más reciente se mantiene en la memoria, y en archivos temporales cuando ocupa mucho. Lo más antiguo se descarta continuamente. Al cerrar un juego, el resto se descarta pasado más o menos lo que dura tu clip más largo.", "Nada se convierte en un clip hasta que lo guardas. Los clips se conservan hasta que los borras."]],
    ["Las apps silenciadas siguen en tus clips", ["Un clip guardado contiene una pista separada por cada app grabada, incluidas las que no se oyen en la mezcla principal. Quien reciba el archivo original podría escucharlas. Compruébalo antes de compartir un clip, o usa el ajuste que impide que una app se grabe."]],
    ["Las voces de otras personas", ["Si estás en una llamada, Kept puede grabar las voces de las personas con las que hablas. Avísalas y respeta las normas de tu país sobre grabar y compartir conversaciones."]],
    ["Dónde están tus datos", ["Los clips se guardan en una carpeta llamada Kept dentro de tu carpeta de vídeos, salvo que elijas otra. Los ajustes, tus favoritos y elecciones de sonido, la grabación temporal y un registro se guardan en tus carpetas de usuario de Windows. El registro contiene mensajes técnicos, que pueden incluir nombres de juegos y dónde se guardaron los clips."]],
    ["Qué recopilamos y compartimos", ["Nada. Kept no tiene cuenta, anuncios, analíticas ni informes de fallos automáticos, y no envía tus datos por internet. No los vendemos ni los compartimos, porque nunca los tenemos.", "Si guardas los clips en una carpeta que sincroniza otro servicio, como OneDrive, ese servicio trata los archivos según su propia política."]],
    ["Tus opciones", ["Puedes desactivar la grabación o el micrófono, indicar apps que nunca deben grabarse y borrar tus clips, ajustes y registro cuando quieras. Windows también tiene sus propios ajustes de privacidad del micrófono. Desinstalar Kept no borra los clips guardados."]],
    ["Esta web y Microsoft Store", ["Esta web no usa cookies ni analíticas. Está alojada en GitHub Pages, y GitHub puede registrar la dirección IP de los visitantes por seguridad. Consulta la <a href=\"https://docs.github.com/es/site-policy/privacy-policies/github-general-privacy-statement\">declaración de privacidad de GitHub</a>. Si obtienes Kept en Microsoft Store, Microsoft gestiona esa descarga según <a href=\"https://privacy.microsoft.com/es-es/privacystatement\">su propia declaración de privacidad</a>."]],
    ["Cambios", ["Tenemos previsto añadir subidas opcionales a los servicios en la nube que elijas. Actualizaremos esta política antes de publicar cualquier función que envíe datos fuera de tu PC. La fecha de arriba indica la última versión."]],
    ["Contacto", [`Haz tu pregunta <a href="${REPO}/issues">abriendo una incidencia en GitHub</a>. Son públicas, así que no incluyas información privada.`]]] },
};

const list = (l) => `<ul>${l.map((x) => `<li>${x}</li>`).join("")}</ul>`;
function page(t, path, title, desc, body, script = "") {
  // Every page sits `depth` folders below the site's root.
  const rel = (to) => ("../".repeat(path.split("/").length - 1) || "./") + to;
  const tail = path.replace(/^es\//, ""), other = t.lang === "en" ? "es/" + tail : tail, home = rel(t.lang === "es" ? "es/" : "");
  const html = `<!doctype html>
<html lang="${t.lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${title}</title><meta name="description" content="${desc}"><meta name="theme-color" content="#0e0f12">
<meta property="og:title" content="${title}"><meta property="og:description" content="${desc}"><meta property="og:url" content="${SITE}${path}">
<link rel="canonical" href="${SITE}${path}"><link rel="alternate" hreflang="${t.lang}" href="${SITE}${path}"><link rel="alternate" hreflang="${t.other}" href="${SITE}${other}">
<link rel="icon" href="${rel("logo.svg")}" type="image/svg+xml"><link rel="stylesheet" href="${rel("style.css")}"></head><body>
<a class="skip" href="#main">${t.skip}</a>
<header class="wrap"><a class="brand" href="${home}">${logo}Kept</a><nav><a href="${home}privacy/">${t.privacy}</a><a href="${rel(other)}" lang="${t.other}" hreflang="${t.other}">${t.otherName}</a></nav></header>
<main id="main">${body(home)}</main>
<footer class="wrap"><p>${t.foot}</p><p><a href="${home}">${t.home}</a><a href="${home}privacy/">${t.privacy}</a><a href="${REPO}">GitHub</a></p></footer>${script}</body></html>
`;
  mkdirSync("./" + path, { recursive: true }); writeFileSync(`./${path}index.html`, html);
}
for (const t of [en, es]) {
  const base = t.lang === "es" ? "es/" : "";
  page(t, base, t.title, t.desc, (home) => `
<section class="hero wrap"><h1>${t.h1}</h1><div><p class="lead">${t.lead}</p><p class="actions"><a class="button" href="#mixer">${t.try}</a><a href="${REPO}">${t.follow}</a></p></div></section>
<section class="mixer" id="mixer" data-heard="${t.heard}" data-none="${t.none}" data-on="${t.on}" data-off="${t.off}"><div class="wrap"><div class="intro"><h2>${t.demoH}</h2><p>${t.demoP}</p></div>
<div class="desk"><div class="tracks">${t.apps.map((a, i) => `<button type="button" class="track" aria-pressed="${i !== 2}"><span class="name">${a}</span><svg viewBox="0 0 600 40" preserveAspectRatio="none" aria-hidden="true"><path/></svg><span class="state">${i !== 2 ? t.on : t.off}</span></button>`).join("")}</div>
<div class="result"><h3>${t.mix}</h3><svg viewBox="0 0 600 120" preserveAspectRatio="none" aria-hidden="true"><path/></svg><p class="heard" aria-live="polite"></p></div></div><p class="small">${t.note}</p></div></section>
<section class="key wrap"><h2>${t.keyH}</h2><div class="line" aria-hidden="true"><div class="past"><span>${t.before}</span></div><div class="now"><kbd>F8</kbd><span>${t.press}</span></div><div class="clip">${t.saved}</div></div><div class="two"><p>${t.keyP}</p><p>${t.keyP2}</p></div></section>
<section class="close wrap"><h2>${t.closeH}</h2><p>${t.closeP}</p></section>
<section class="quality"><div class="wrap"><div class="intro"><h2>${t.qH}</h2><p>${t.qP}</p></div><dl>${t.q.map(([a, b]) => `<div><dt>${a}</dt><dd>${b}</dd></div>`).join("")}</dl><p class="small">${t.qNote}</p></div></section>
<section class="light wrap"><div class="intro"><h2>${t.lightH}</h2><p>${t.lightP}</p></div><dl>${t.light.map(([a, b]) => `<div><dt>${a}</dt><dd>${b}</dd></div>`).join("")}</dl><p class="small">${t.lightNote}</p></section>
<section class="yours"><div class="wrap"><h2>${t.yoursH}</h2><div><p>${t.yoursP}</p><p><a href="${home}privacy/">${t.yoursA}</a></p></div></div></section>
<section class="status wrap"><h2>${t.statusH}</h2><div><div><h3>${t.ready}</h3>${list(t.readyL)}</div><div><h3>${t.building}</h3>${list(t.buildingL)}</div><div><h3>${t.later}</h3>${list(t.laterL)}</div></div></section>
<section class="faq wrap"><h2>${t.faqH}</h2><div>${t.faq.map(([q, a]) => `<details><summary>${q}</summary><p>${a}</p></details>`).join("")}</div></section>`,
    `<script src="${base ? "../" : ""}mixer.js" defer></script>`);
  const p = policy[t.lang];
  page(t, base + "privacy/", `${p.h} - Kept`, p.intro, () => `<article class="policy wrap"><h1>${p.h}</h1><p class="small">${p.date}</p><p class="lead">${p.intro}</p>${p.s.map(([h, b]) => `<h2>${h}</h2>${b.map((x) => (Array.isArray(x) ? list(x) : `<p>${x}</p>`)).join("")}`).join("")}</article>`);
}
writeFileSync("logo.svg", `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="#7f77dd"><title>Kept</title><rect x="10" y="10" width="14" height="44" rx="3"/><path d="M54,10L54,54L27,32z" stroke="#7f77dd" stroke-width="3" stroke-linejoin="round"/></svg>\n`);
writeFileSync(".nojekyll", "");
