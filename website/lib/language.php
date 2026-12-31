<?php
// Which of our languages a browser prefers.

declare(strict_types=1);

/** `$wanted` is the header Accept-Language, such as "fr, de;q=0.8, en;q=0.5". */
function preferred_language(string $wanted): string
{
    [$best, $weight] = ['en', 0.0];
    foreach (explode(',', $wanted) as $entry) {
        $parts = explode(';', strtolower(trim($entry)));
        $language = explode('-', trim($parts[0]))[0];
        $quality = preg_match('/^\s*q\s*=\s*([0-9.]+)\s*$/', $parts[1] ?? '', $found) === 1 ? (float) $found[1] : 1.0;
        // The first one wins if several are wanted equally.
        if (in_array($language, ['en', 'de'], true) && $quality > $weight) {
            [$best, $weight] = [$language, $quality];
        }
    }
    return $best;
}
