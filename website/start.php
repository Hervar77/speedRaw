<?php
// The address without a language leads to the one the browser prefers. Nothing is remembered: whoever
// changes the language stays on its pages.
require __DIR__ . '/lib/language.php';
header('Vary: Accept-Language');
header('Cache-Control: no-cache');
header('Location: /' . preferred_language((string) ($_SERVER['HTTP_ACCEPT_LANGUAGE'] ?? '')) . '/', true, 302);
