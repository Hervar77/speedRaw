<?php
// Tests lib/changelog.php: php website/test.php

declare(strict_types=1);

require __DIR__ . '/lib/changelog.php';
require __DIR__ . '/lib/language.php';

function check(bool $right, string $what): void
{
    if (!$right) {
        fwrite(STDERR, "wrong: $what\n");
        exit(1);
    }
}

foreach ([
    '' => 'en', 'de' => 'de', 'de-DE,de;q=0.9,en;q=0.8' => 'de', 'en-US,en;q=0.9,de;q=0.8' => 'en', 'fr' => 'en',
    'fr, en;q=0.5, de;q=0.8' => 'de', 'DE-at' => 'de', 'de;q=0, en' => 'en', '*' => 'en', ';;q=x,,' => 'en', 'nds, de;q=0.7' => 'de',
] as $wanted => $language) {
    check(preferred_language((string) $wanted) === $language, "language for '$wanted'");
}

$html = changelog_html("# Title\n\nNote\n\n## 0.2.0 <b>\n\n### New\n\n- **Bold:** *name* `a*b` & <script>\n- [Link](https://x.y)\n\n## 0.1.0\n\n- Last\n");
$wanted = "<h2>0.2.0 &lt;b&gt;</h2>\n<h3>New</h3>\n<ul><li><strong>Bold:</strong> <em>name</em> <code>a*b</code> &amp; &lt;script&gt;</li>\n"
    . "<li>Link</li>\n</ul><h2>0.1.0</h2>\n<ul><li>Last</li>\n</ul>";
check($html === $wanted, "HTML:\n$html");

foreach (['en' => 'CHANGELOG.md', 'de' => 'docs/CHANGELOG.de.md'] as $language => $file) {
    $text = (string) file_get_contents(__DIR__ . '/../' . $file);
    $entries = preg_match_all('/^- /m', $text);
    check($entries > 20 && substr_count(changelog_html($text), '<li>') === $entries, "entries of $file");
    check(str_ends_with(CHANGELOGS[$language], "/main/$file"), "address of $file");
}

$folder = sys_get_temp_dir() . '/changelog-' . getmypid();
mkdir($folder);
[$source, $copy] = ["$folder/source.md", "$folder/copy.md"];
[$old, $new] = ["# A\n\n## Old\n", "# A\n\n## New\n"];
file_put_contents($copy, $old);
file_put_contents($source, $new);
check(current_text($source, $copy) === $old, 'a fresh copy is used');
touch($copy, time() - MAX_AGE - 10);
check(current_text($source, $copy) === $new, 'an old copy is renewed');
foreach (["<html>404</html>\n", "# A\n\n## Half", ''] as $broken) {
    file_put_contents($source, $broken);
    touch($copy, time() - MAX_AGE - 10);
    check(current_text($source, $copy) === $new, 'broken answers are ignored');
}
unlink($source);
touch($copy, time() - MAX_AGE - 10);
check(current_text($source, $copy) === $new, 'the copy stays if nothing answers');
check(time() - filemtime($copy) < 10, 'the next try is an hour later');
check(glob("$folder/*") === [$copy], 'nothing is left behind');
unlink($copy);
rmdir($folder);
echo "everything right\n";
