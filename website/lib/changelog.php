<?php
// Shows the changelog from GitHub on the website. The web server fetches it, at most once an hour, so
// that visitors do not contact GitHub, and nothing has to be uploaded for a new version.

declare(strict_types=1);

const CHANGELOGS = [
    'en' => 'https://raw.githubusercontent.com/Hervar77/speedRaw/main/CHANGELOG.md',
    'de' => 'https://raw.githubusercontent.com/Hervar77/speedRaw/main/docs/CHANGELOG.de.md',
];
const MAX_AGE = 3600;

function fetch_text(string $url): ?string
{
    if (function_exists('curl_init') && str_starts_with($url, 'https://')) {
        $request = curl_init($url);
        curl_setopt_array($request, [
            CURLOPT_RETURNTRANSFER => true,
            CURLOPT_FAILONERROR => true,
            CURLOPT_CONNECTTIMEOUT => 3,
            CURLOPT_TIMEOUT => 5,
            CURLOPT_USERAGENT => 'speedraw.org',
        ]);
        $text = curl_exec($request);
    } else {
        $context = stream_context_create(['http' => ['timeout' => 5, 'user_agent' => 'speedraw.org']]);
        $text = @file_get_contents($url, false, $context);
    }
    // An error page or half a file must not replace what is there.
    $complete = is_string($text) && strlen($text) < 1_000_000 && str_starts_with($text, '# ') && str_ends_with($text, "\n");
    return $complete && str_contains($text, "\n## ") ? $text : null;
}

/** The copy next to this file, renewed if it is too old. It stays if GitHub cannot be reached. */
function current_text(string $url, string $copy): string
{
    clearstatcache();
    if (!is_file($copy) || time() - (int) filemtime($copy) > MAX_AGE) {
        // First, so that not every visitor tries again while GitHub is unreachable.
        @touch($copy);
        $text = fetch_text($url);
        if ($text !== null) {
            $new = $copy . '.' . getmypid() . '.new';
            if (@file_put_contents($new, $text) === strlen($text)) {
                @rename($new, $copy);
            } else {
                @unlink($new);
            }
        }
    }
    return (string) @file_get_contents($copy);
}

function inline_html(string $text): string
{
    $text = htmlspecialchars($text, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
    $text = preg_replace('/\[([^\]]+)\]\([^)]*\)/u', '$1', $text) ?? $text;
    $text = preg_replace('/`([^`]+)`/u', '<code>$1</code>', $text) ?? $text;
    $text = preg_replace('/\*\*(.+?)\*\*/u', '<strong>$1</strong>', $text) ?? $text;
    return preg_replace('/\*(.+?)\*/u', '<em>$1</em>', $text) ?? $text;
}

/** Only headings and entries, the notes in between are for those who work on the program. */
function changelog_html(string $text): string
{
    $html = '';
    $list = false;
    foreach (preg_split('/\R/', $text) ?: [] as $line) {
        $entry = str_starts_with($line, '- ');
        $heading = preg_match('/^(##|###) (.+)$/', $line, $found) === 1;
        if (!$entry && !$heading) {
            continue;
        }
        if ($entry !== $list) {
            $html .= $entry ? '<ul>' : '</ul>';
            $list = $entry;
        }
        $tag = $entry ? 'li' : 'h' . strlen($found[1]);
        $html .= "<$tag>" . inline_html($entry ? substr($line, 2) : $found[2]) . "</$tag>\n";
    }
    return $html . ($list ? '</ul>' : '');
}

function changelog(string $language): string
{
    return changelog_html(current_text(CHANGELOGS[$language], __DIR__ . "/changelog.$language.md"));
}
