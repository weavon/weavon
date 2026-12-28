pub(crate) const HEAD: &str = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="{policy}">
<meta name="referrer" content="no-referrer">
<title>{title}</title>
<style>body{font:16px/1.5 system-ui,sans-serif;margin:0;color:#1d1d1f;background:#fff}main{max-width:46rem;margin:0 auto;padding:2rem 1rem}h1{font-size:1.5rem;margin:0 0 1rem}form{display:flex;gap:.5rem}input{flex:1;font:inherit;padding:.5rem .75rem;border:1px solid #8a8a8e;border-radius:.375rem}button{font:inherit;padding:.5rem 1rem;border:0;border-radius:.375rem;background:#1d1d1f;color:#fff}.hidden{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)}ol{padding:0;list-style:none}li{margin:0 0 1.25rem}a{color:#0b57d0}.path{color:#5f6368;font-size:.875rem;margin:0}p{white-space:pre-wrap;overflow-wrap:anywhere}section{padding:.25rem .5rem;border-radius:.375rem}section:target{background:#fff3b0}@media (prefers-color-scheme:dark){body{background:#151516;color:#f2f2f7}a{color:#8ab4f8}input{background:#1f1f21;color:inherit}button{background:#f2f2f7;color:#151516}.path{color:#a1a1a6}section:target{background:#4a3f00}}</style>
</head>
"#;

pub(crate) const SEARCH: &str = r#"<body>
<main>
<h1>{title}</h1>
<form id="search" role="search" action="index.html"><label class="hidden" for="q">Search</label><input id="q" name="q" type="search" autocomplete="off" autofocus><button>Search</button></form>
<p id="status" aria-live="polite"></p>
<ol id="results"></ol>
</main>
<script src="data/meta.js"></script>
<script src="vault.js"></script>
</body>
</html>
"#;
