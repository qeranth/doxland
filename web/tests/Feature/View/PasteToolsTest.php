<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Appeal;
use App\Core\Data\CollectionPage;
use App\Core\Data\Diff;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\PublicStats;
use App\Core\Data\Revision;
use App\Core\Data\TrendingPage;
use App\Core\Data\ViewContent;
use App\Support\CodePrefs;
use App\Support\Integrity\IntegrityManifest;
use App\View\Format;
use App\View\JsonScript;
use Illuminate\Support\HtmlString;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PasteToolsTest extends TestCase
{
    use RendersPages;

    private const ENVELOPE_ID = 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';

    /** @return array<string, mixed> */
    private static function sealed(string $mode = 'key'): array
    {
        return ['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'syntax' => 'text', 'kind' => null, 'lang' => null, 'dir' => null,
            'discoverable' => false, 'reactions' => [], 'e2e' => ['v' => 2, 'id' => self::ENVELOPE_ID, 'mode' => $mode]];
    }

    /** @return array<string, mixed> */
    private static function edited(int $revision): array
    {
        return ['revision' => $revision, 'updated_at' => '2026-11-04T11:00:00Z', 'revision_changes' => ['content']];
    }

    /**
     * @param  array<string, mixed>  $paste
     * @param  array<string, bool>  $viewer
     * @param  array<string, mixed>  $extra
     */
    private function show(array $paste = [], array $viewer = [], array $extra = []): string
    {
        $meta = self::meta($paste + ['discoverable' => false, 'reactions' => []]);
        $document = $meta->encrypted ? null : self::plainDocument(['eggs', 'bread']);

        return $this->page('/p/'.self::ID, 'paste.show', self::pasteData($meta, self::viewerOf($viewer), $document, $extra));
    }

    public function test_an_encrypted_paste_carries_every_hook_and_island_and_never_names_the_password(): void
    {
        $html = $this->show(self::sealed('passphrase'), ['can_report' => true, 'can_edit' => true], ['envelope' => JsonScript::encode('RFhFMgIBAQ')]);
        $this->assertStringContainsString('<title>encrypted paste - doxland', $html);
        $this->assertSame(1, self::nodes($html, '//div[@id="e2e-view" and @data-e2e-view and @data-e2e-mode="passphrase" and @data-e2e-burn="0"]'));
        $this->assertSame(1, self::nodes($html, '//div[@id="e2e-doc" and @hidden]'));
        $this->assertSame(0, self::nodes($html, '//*[@id="doc"]'));
        foreach (['data-e2e-status', 'data-e2e-progress', 'data-e2e-cancel', 'data-e2e-unlock', 'data-e2e-tools', 'data-e2e-copy-link', 'data-e2e-hide-key', 'data-e2e-link-warning', 'data-e2e-meta'] as $hook) {
            $this->assertSame(1, self::nodes($html, '//*[@'.$hook.']'), $hook);
        }
        $this->assertSame(['the link is the key: anyone you give it to can read this paste. [ hide the key ] removes it from the address bar of this tab.'], self::texts($html, '//p[@data-e2e-link-warning]'));
        $this->assertSame(1, self::nodes($html, '//p[@data-e2e-link-warning]/span[@class="nowrap"]'));
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-e2e-envelope">"RFhFMgIBAQ"</script>#', $html);
        $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-lang-names">(.*?)</script>#', $html, $names));
        $json = $names[1] ?? '';
        $this->assertStringNotContainsString('<', $json);
        $decoded = json_decode($json, true, 2, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $this->assertCount(27, $decoded);
        $this->assertSame('türkçe', $decoded['tr'] ?? null);
        $this->assertSame('العربية', $decoded['ar'] ?? null);
        $this->assertSame(1, self::nodes($html, '//input[@type="password" and @id="e2e-pass" and @autocomplete="off" and @spellcheck="false" and not(@name)]'));
        $this->assertSame(0, self::nodes($html, '//input[@name="passphrase" or @name="password" or @name="key"]'));
        $links = self::xpath($html)->query('//main//a[contains(@href, "/p/'.self::ID.'/")]');
        $this->assertNotFalse($links);
        $this->assertGreaterThan(2, $links->length);
        foreach ($links as $link) {
            $this->assertInstanceOf(\DOMElement::class, $link);
            $this->assertTrue($link->hasAttribute('data-keep-fragment'), $link->getAttribute('href'));
        }
    }

    public function test_a_members_only_paste_does_not_say_that_its_link_lets_anyone_read_it(): void
    {
        $html = $this->show(['visibility' => 'crew', 'crew' => ['tag' => 'ink', 'mode' => 'members']] + self::sealed(), [], ['envelope' => JsonScript::encode('RFhFMgIBAQ')]);
        $this->assertSame(1, self::nodes($html, '//*[@data-e2e-tools]'));
        $this->assertSame(0, self::nodes($html, '//*[@data-e2e-link-warning]'));
    }

    public function test_encrypted_comments_are_islands_and_their_form_never_submits_plaintext(): void
    {
        $sealed = self::threadComment(['body' => '', 'envelope' => str_repeat('Q', 491)]);
        $plain = self::threadComment(['id' => '0199a2b4-0000-7000-8000-00000000c002', 'body' => 'old <i>plain</i>']);
        $html = $this->show(self::sealed() + ['comment_count' => 2], ['can_comment' => true], [
            'envelope' => JsonScript::encode('RFhFMgIBAQ'),
            'comments' => new Page([$sealed, $plain], null),
            'commentFormToken' => str_repeat('c', 43),
        ]);
        $this->assertSame(['[encrypted comment]'], self::texts($html, '//div[contains(@class, "c-body") and @data-e2e-comment="'.$sealed->id.'"]'));
        $this->assertStringContainsString('old &lt;i&gt;plain&lt;/i&gt;', $html);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-e2e-comments">\[\{"id":"'.$sealed->id.'","envelope":"Q{491}"\}\]</script>#', $html);
        $form = '//form[@data-e2e-comment-form and @data-keep-fragment]';
        $forms = self::nodes($html, '//form[contains(@action, "/comments")]');
        $this->assertSame(3, $forms);
        $this->assertSame($forms, self::nodes($html, $form));
        $this->assertSame($forms, self::nodes($html, $form.'//input[@type="hidden" and @name="body" and @value="" and @data-e2e-sealed]'));
        $this->assertSame($forms, self::nodes($html, $form.'//input[@type="hidden" and @name="encrypted" and @value="1"]'));
        $this->assertSame($forms, self::nodes($html, $form.'//textarea[@data-e2e-plain and not(@name) and @spellcheck="false" and @maxlength="2000"]'));
        $this->assertSame($forms, self::nodes($html, '//*[@name="body"]'));
        $this->assertSame(0, self::nodes($html, '//textarea[@data-mentions] | //script[@id="doxland-mention-names"]'));
    }

    public function test_a_grant_read_says_how_long_the_page_works_and_offers_only_copy(): void
    {
        $burn = $this->show(['burn_after_read' => true, 'max_views' => null], extra: ['burned' => true, 'grantSeconds' => 42]);
        $this->assertSame(1, self::nodes($burn, '//main//p[contains(@class, "notice-info") and contains(., "42")]'));
        $this->assertSame(['[ copy ]'], self::labels($burn, '//div[contains(@class, "paste-actions")]/*'));
        foreach (['/raw/', '/download', '/report', 'id="about"', 'data-reactions', 'data-next'] as $absent) {
            $this->assertStringNotContainsString($absent, $burn);
        }
        $limited = $this->show(['max_views' => 5, 'views_left' => 2], extra: ['burned' => true, 'grantSeconds' => 59]);
        $this->assertSame(['[*] 2 views are left. this page works for 59 more seconds.'], self::texts($limited, '//main//p[contains(@class, "notice-info")]'));
        $last = $this->show(['max_views' => 5, 'views_left' => 0], extra: ['burned' => true, 'grantSeconds' => 10]);
        $this->assertSame(['[*] that was the last view. this page works for 10 more seconds.'], self::texts($last, '//main//p[contains(@class, "notice-info")]'));
        $owner = $this->show(['max_views' => 5, 'views_left' => 4], ['is_owner' => true]);
        $this->assertSame(['[*] you wrote this paste, so reading it uses no view.'], self::texts($owner, '//main//p[contains(@class, "notice-info")]'));
    }

    public function test_the_owner_of_a_hidden_paste_sees_the_appeal_state_and_the_escaped_note(): void
    {
        $appeal = Appeal::fromArray(self::appeal(['status' => 'denied', 'decided_at' => '2026-11-01T08:00:00Z', 'decision_note' => "<b>no</b>\nsecond line"]));
        $html = $this->show(['status' => 'hidden'], ['is_owner' => true], ['appeal' => $appeal, 'appealable' => false]);
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "notice-error")]//time[@datetime="2026-11-01T08:00:00Z"]'));
        $this->assertStringContainsString('&lt;b&gt;no&lt;/b&gt;'."\n".'second line', $html);
        $this->assertStringNotContainsString('<b>no</b>', $html);
        $this->assertSame(0, self::nodes($html, '//a[@href="http://127.0.0.1/p/'.self::ID.'/appeal"]'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/account/appeals"]'));
    }

    public function test_right_to_left_pages_keep_code_left_to_right(): void
    {
        $meta = self::meta(['syntax' => 'python', 'kind' => 'code', 'lang' => 'und', 'line_count' => 1, 'size_bytes' => 9]);
        $document = ViewContent::fromArray(self::documentContent(self::codeDocument("print(1)\n")), 10_000, 1_048_576)->document;
        $html = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($meta, self::viewerOf(), $document), locale: 'ar');
        $this->assertStringContainsString('<html lang="ar" dir="rtl"', $html);
        $this->assertSame(1, self::nodes($html, '//div[@class="code-box" and @dir="ltr"]/table[@class="paste-code"]'));
        $this->assertSame(1, self::nodes($html, '//textarea[@id="paste-text" and @hidden]'));
    }

    public function test_the_view_limited_page_counts_the_views_left_and_recognises_the_author(): void
    {
        $limited = self::meta(['max_views' => 5, 'views_left' => 1, 'owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'discoverable' => false, 'reactions' => []]);
        $html = $this->page('/p/'.self::ID, 'paste.burn', ['paste' => $limited]);
        $this->assertSame(['this paste can only be opened a few times'], self::texts($html, '//main//h2'));
        $this->assertSame(['it can be opened 1 more time. after that it is deleted.'], self::texts($html, '//p[@class="lead"]'));
        $this->assertSame(1, self::nodes($html, '//form[@method="post" and @action="http://127.0.0.1/p/'.self::ID.'/read" and @data-keep-fragment]//button[contains(@class, "primary")]'));
        $this->assertSame(0, self::nodes($html, '//p[@class="meta" and contains(., "you wrote")]'));
        $author = self::user('user', 'zoe_writes');
        $author->forceFill(['id' => self::OWNER]);
        $mine = $this->page('/p/'.self::ID, 'paste.burn', ['paste' => $limited], $author);
        $this->assertSame(['you wrote this paste, so opening it uses no view.'], self::texts($mine, '//main//p[@class="meta" and contains(., "you wrote")]'));
        $burn = $this->page('/p/'.self::ID, 'paste.burn', ['paste' => self::meta(['burn_after_read' => true, 'discoverable' => false, 'reactions' => []])]);
        $this->assertSame(['this paste can be read once'], self::texts($burn, '//main//h2'));
        $this->assertSame(['[ open it ]'], self::texts($burn, '//main//button'));
    }

    public function test_the_history_offers_diffs_against_the_previous_live_version_and_hides_removed_content(): void
    {
        $revisions = [
            Revision::fromArray(self::revision(['revision' => 4, 'current' => true, 'superseded_at' => null, 'title' => 'v4 <b>', 'changes' => ['content', 'title'], 'message' => 'fix <it>'])),
            Revision::fromArray(self::revision(['revision' => 3, 'title' => '', 'size_bytes' => 0, 'line_count' => 0, 'changes' => ['content'], 'removed' => ['at' => '2026-11-01T09:00:00Z', 'by' => 'staff']])),
            Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['content']])),
            Revision::fromArray(self::revision(['revision' => 1])),
        ];
        $html = $this->page('/p/'.self::ID.'/history', 'paste.history', [
            'paste' => self::meta(self::edited(4)),
            'viewer' => self::viewerOf(['is_owner' => true]),
            'revisions' => $revisions,
        ]);
        $this->assertSame(4, self::nodes($html, '//ol[@class="versions" and @reversed]/li'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/p/'.self::ID.'/diff/2/4"]'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/p/'.self::ID.'/diff/1/2"]'));
        $this->assertStringNotContainsString('/diff/3/', $html);
        $this->assertStringNotContainsString('/rev/3"', $html);
        $this->assertSame(1, self::nodes($html, '//span[@class="removed-note"]'));
        $this->assertStringContainsString('fix &lt;it&gt;', $html);
        $this->assertStringNotContainsString('<it>', $html);
        $this->assertSame(2, self::nodes($html, '//form[contains(@action, "/remove")]/button[contains(@class, "danger") and @data-confirm]'));
        $this->assertStringNotContainsString('/rev/4/remove', $html);
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/raw/'.self::ID.'/rev/2"]'));
        $sealed = $this->page('/p/'.self::ID.'/history', 'paste.history', [
            'paste' => self::meta(self::sealed() + self::edited(4)),
            'viewer' => self::viewerOf(['is_owner' => true]),
            'revisions' => $revisions,
        ]);
        $this->assertStringNotContainsString('fix &lt;it&gt;', $sealed);
        $this->assertStringNotContainsString('/raw/', $sealed);
        $this->assertSame(1, self::nodes($sealed, '//p[@class="share-title"]/a[@data-keep-fragment]/bdi[@data-e2e-title]'));
    }

    public function test_the_diff_page_renders_both_layouts_the_counts_and_escapes_the_lines(): void
    {
        $diff = Diff::fromArray([
            'from' => 1, 'to' => 2, 'mode' => 'coarse', 'identical' => false,
            'stats' => ['added' => 1, 'removed' => 1, 'unchanged' => 0],
            'hunks' => [['old_start' => 1, 'old_count' => 1, 'new_start' => 1, 'new_count' => 1, 'lines' => [
                ['del', 1, null, [['d', 'a<b']], false],
                ['ins', null, 1, [['a', 'a>b']], false],
            ]]],
            'truncated' => true,
        ], 1, 2);
        $html = $this->page('/p/'.self::ID.'/diff/1/2', 'paste.diff', ['paste' => self::meta(self::edited(2)), 'diff' => $diff, 'from' => 1, 'to' => 2, 'envelopeA' => null, 'envelopeB' => null]);
        $this->assertSame(1, self::nodes($html, '//div[contains(@class, "diff-split") and @dir="ltr" and @role="region" and @tabindex="0"]/table[contains(@class, "paste-diff-split")]'));
        $this->assertSame(1, self::nodes($html, '//div[contains(@class, "diff-unified") and @dir="ltr" and @role="region"]/table[@class="paste-diff"]'));
        $this->assertSame(['+1 line', '-1 line', '0 unchanged'], self::texts($html, '//p[contains(@class, "diff-stats")]/bdi'));
        $this->assertSame(2, self::nodes($html, '//main//p[contains(@class, "notice-info")]'));
        $this->assertStringContainsString('<del class="d-whole">a&lt;b</del>', $html);
        $this->assertStringContainsString('<ins class="d-whole">a&gt;b</ins>', $html);
        $encrypted = $this->page('/p/'.self::ID.'/diff/1/2', 'paste.diff', ['paste' => self::meta(self::sealed() + self::edited(2)), 'diff' => null, 'from' => 1, 'to' => 2, 'envelopeA' => JsonScript::encode('A'), 'envelopeB' => JsonScript::encode('B')]);
        $this->assertSame(1, self::nodes($encrypted, '//div[@class="diff" and @data-diff-target]'));
        $this->assertMatchesRegularExpression('#id="doxland-e2e-envelope-a">"A"</script>#', $encrypted);
        $this->assertMatchesRegularExpression('#id="doxland-e2e-envelope-b">"B"</script>#', $encrypted);
        $this->assertSame(0, self::nodes($encrypted, '//input[@type="password" and @name]'));
        $this->assertStringNotContainsString('paste-diff-split', $encrypted);
    }

    public function test_the_share_page_leads_with_the_link_and_folds_the_embed_code_escaped(): void
    {
        $snippet = '<iframe src="http://127.0.0.1/p/'.self::ID.'/embed" title="a &quot;b&quot;"></iframe>';
        $html = $this->page('/p/'.self::ID.'/qr', 'paste.qr', [
            'paste' => self::meta(),
            'url' => 'http://127.0.0.1/p/'.self::ID,
            'unicode' => "█▀▄ \n▀▀▀ ",
            'ascii' => "##  ##\n  ##  ",
            'clientQr' => false,
            'embeddable' => true,
            'snippet' => $snippet,
        ], locale: 'ar');
        $this->assertSame(['http://127.0.0.1/p/'.self::ID], self::texts($html, '//code[@id="share-url" and @dir="ltr"]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-copy="#share-url" and contains(@class, "primary") and @hidden]'));
        $this->assertSame(2, self::nodes($html, '//pre[contains(@class, "qr") and @dir="ltr"]'));
        $this->assertStringContainsString("█▀▄ \n▀▀▀ </pre>", $html);
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "more")]//textarea[@id="embed-code" and @readonly and @dir="ltr"]'));
        $this->assertStringContainsString('&lt;iframe src=&quot;http://127.0.0.1/p/'.self::ID.'/embed&quot; title=&quot;a &amp;quot;b&amp;quot;&quot;&gt;&lt;/iframe&gt;</textarea>', $html);
        $this->assertStringNotContainsString('<iframe', $html);
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/p/'.self::ID.'/qr.svg" and @download]'));
        $client = $this->page('/p/'.self::ID.'/qr', 'paste.qr', [
            'paste' => self::meta(self::sealed()),
            'url' => 'http://127.0.0.1/p/'.self::ID,
            'unicode' => null,
            'ascii' => null,
            'clientQr' => true,
            'embeddable' => false,
            'snippet' => null,
        ]);
        $this->assertSame(1, self::nodes($client, '//div[@data-qr-client and @data-paste-id="'.self::ID.'"]//pre[@data-qr-unicode]'));
        $this->assertSame(1, self::nodes($client, '//code[@id="share-url" and @data-qr-url]'));
        $this->assertStringNotContainsString('embed-code', $client);
        $this->assertStringNotContainsString('qr.svg', $client);
    }

    public function test_the_embed_is_minimal_and_runs_no_script(): void
    {
        $content = ViewContent::fromArray(self::documentContent(self::textDocument("<b>x</b>\nline two\n", [
            'truncated' => true,
            'shown' => ['lines' => 1, 'bytes' => 9],
            'blocks' => [['type' => 'paragraph', 'from' => 1, 'to' => 1, 'dir' => 'ltr', 'lang' => 'en', 'reflow' => false, 'joins' => [], 'lines' => [[['t', '<b>x</b>']]]]],
        ])), 1_000, 262_144);
        $html = $this->page('/p/'.self::ID.'/embed', 'paste.embed', [
            'paste' => PasteMeta::fromArray(self::paste(['title' => 'a <title>', 'syntax' => 'text', 'display' => 'auto', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr'])),
            'document' => $content->document,
            'view' => 'auto',
            'display' => 'auto',
            'viewSwitch' => [],
            'codePrefs' => CodePrefs::defaults(),
            'fallback' => null,
            'url' => 'http://127.0.0.1/p/'.self::ID,
        ]);
        foreach (['<script', '<form', '<nav'] as $absent) {
            $this->assertStringNotContainsString($absent, $html);
        }
        $this->assertStringContainsString('<body class="embed">', $html);
        $this->assertStringContainsString('<bdi class="embed-title">a &lt;title&gt;</bdi>', $html);
        $this->assertStringContainsString('target="_blank" rel="noopener noreferrer">[&nbsp;open on doxland&nbsp;]</a>', $html);
        $this->assertStringContainsString('only the first 1 line is shown here.', $html);
        $this->assertStringContainsString('<span class="ln-t" id="L1">&lt;b&gt;x&lt;/b&gt;</span>', $html);
        $this->assertStringContainsString('<base target="_blank">', $html);
        $error = $this->page('/p/'.self::ID.'/embed', 'embed.error', ['status' => 503]);
        $this->assertStringContainsString('[503] doxland is unavailable right now.', $error);
        $this->assertStringNotContainsString('<script', $error);
        $this->assertStringContainsString('[404]', $this->page('/p/'.self::ID.'/embed', 'embed.error', ['status' => 500]));
    }

    public function test_a_copy_of_an_encrypted_paste_must_be_encrypted_and_carries_its_source_as_an_island(): void
    {
        $html = $this->page('/new', 'paste.new', [
            'values' => ['title' => '', 'content' => '', 'syntax' => 'auto', 'display' => 'auto', 'expiry' => '1M', 'visibility' => 'unlisted', 'comments_enabled' => true, 'burn_after_read' => false, 'max_views' => ''],
            'fieldErrors' => [], 'retryAfter' => null, 'displays' => ['auto', 'text', 'code'],
            'syntaxes' => ['auto' => 'find out automatically', 'text' => 'Plain text', 'python' => 'Python'],
            'expiries' => ['1d', '1M'], 'visibilities' => ['public', 'unlisted'], 'challenge' => null, 'guest' => false, 'powRequired' => false,
            'contentMax' => 1_572_864, 'fieldsMeta' => [], 'formToken' => null, 'who' => 'unlisted', 'canPrivate' => true, 'contest' => null, 'termTitle' => null,
            'fork' => ['id' => 'Src0000000AB', 'revision' => 2],
            'forkEnvelope' => JsonScript::encode('ENV'),
        ], self::user());
        $this->assertSame(1, self::nodes($html, '//form[@id="paste-form" and @data-e2e and @data-e2e-fork and @data-e2e-required and @data-content-max="1572864"]'));
        $this->assertSame(['find out automatically', 'Plain text', 'Python'], self::texts($html, '//select[@id="syntax" and @name="syntax"]/option'));
        $this->assertSame(1, self::nodes($html, '//select[@id="syntax"]/option[@value="auto" and @selected]'));
        $this->assertSame(['Src0000000AB', '2'], self::texts($html, '//form[@id="paste-form"]/input[@name="fork_of" or @name="fork_rev"]/@value'));
        $this->assertMatchesRegularExpression('#id="doxland-e2e-fork-envelope">"ENV"</script>#', $html);
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "fork-bar")]'));
        $this->assertSame(0, self::nodes($html, '//textarea[@autofocus]'));
        $this->assertSame(0, self::nodes($html, '//input[@type="password" and @name]'));
        $this->assertStringNotContainsString('data-pow-scope', $html);
    }

    public function test_the_edit_form_of_an_encrypted_paste_names_no_plaintext_field_and_links_the_conflict(): void
    {
        $html = $this->page('/p/'.self::ID.'/edit', 'paste.edit', [
            'paste' => self::meta(self::sealed() + self::edited(4) + ['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes']),
            'values' => ['title' => '', 'content' => '', 'syntax' => 'text', 'visibility' => 'unlisted', 'expiry' => 'keep', 'message' => ''],
            'fieldErrors' => ['_form' => ['revision_conflict']], 'retryAfter' => null,
            'syntaxes' => ['auto' => 'find out automatically', 'text' => 'Plain text'], 'expiries' => ['never', '1d'], 'displays' => ['auto', 'text', 'code'],
            'visibilities' => ['public', 'unlisted', 'private'], 'formToken' => null, 'baseRevision' => 4, 'conflict' => null, 'conflictBase' => null,
            'conflictDiff' => 'http://127.0.0.1/p/'.self::ID.'/diff/3/4', 'envelope' => JsonScript::encode('ENV'), 'contentMax' => 2_097_152, 'fieldsMeta' => [],
            'noindex' => true, 'cryptoWorker' => true,
        ], self::user());
        $form = '//form[@id="paste-form" and @data-e2e-edit and @data-keep-fragment and @data-content-max="2097152"]';
        $this->assertSame(1, self::nodes($html, $form));
        $this->assertSame(1, self::nodes($html, $form.'/input[@type="hidden" and @name="base_revision" and @value="4"]'));
        $this->assertSame(1, self::nodes($html, $form.'//input[@type="hidden" and @name="content" and @value="" and @data-e2e-sealed]'));
        $this->assertSame(0, self::nodes($html, '//textarea[@name] | //select[@name="syntax"] | //input[@id="title" and @name] | //input[@id="message"]'));
        $this->assertSame(1, self::nodes($html, '//main//p[contains(@class, "notice-error")]/span[@class="nowrap"]/a[@href="http://127.0.0.1/p/'.self::ID.'/diff/3/4" and @data-keep-fragment]'));
        $this->assertSame(1, self::nodes($html, '//main//p[contains(@class, "notice-error")]'));
        $this->assertSame(1, self::nodes($html, '//select[@id="expiry"]/option[@value="keep" and @selected]'));
    }

    public function test_the_report_form_of_an_encrypted_paste_offers_the_key_attachment_only_with_its_island(): void
    {
        $base = [
            'paste' => self::meta(self::sealed()),
            'commentId' => null,
            'reasons' => ['spam', 'other'],
            'draftReason' => '',
            'draftDetails' => '',
            'challenge' => null,
            'guest' => false,
            'attachable' => true,
        ];
        $html = $this->page('/p/'.self::ID.'/report', 'paste.report', $base + ['envelope' => JsonScript::encode('ENV')], self::user());
        $this->assertSame(1, self::nodes($html, '//form[@data-keep-fragment]/input[@type="hidden" and @name="review_token" and @value="" and @data-e2e-review-token]'));
        $this->assertSame(1, self::nodes($html, '//div[@data-e2e-attach and @hidden]//input[@type="checkbox" and @data-e2e-attach-toggle and not(@name) and not(@checked)]'));
        $this->assertMatchesRegularExpression('#id="doxland-e2e-envelope">"ENV"</script>#', $html);
        $this->assertSame(1, self::nodes($html, '//p[@class="target"]/a[@data-keep-fragment]/bdi[@data-e2e-title]'));
        $without = $this->page('/p/'.self::ID.'/report', 'paste.report', $base, self::user());
        $this->assertStringNotContainsString('review_token', $without);
        $this->assertStringNotContainsString('doxland-e2e-envelope', $without);
        $this->assertSame(1, self::nodes($without, '//form//p[@class="hint"]'));
    }

    public function test_collections_escape_their_text_and_hide_unavailable_titles(): void
    {
        $page = CollectionPage::fromArray([
            'collection' => self::collection(['description' => "<script>x</script>\nsecond", 'visibility' => 'unlisted', 'items' => 2]),
            'viewer' => ['is_owner' => false, 'is_staff' => true, 'can_report' => true],
            'items' => [
                ['position' => 1, 'paste_id' => self::ID, 'note' => 'see <this>', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste(['title' => 'item <one>'])],
                ['position' => 2, 'paste_id' => 'Gone00000001', 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => null],
            ],
            'page' => 1,
            'pages' => 1,
        ], 1);
        $html = $this->page('/c/Co11ection01', 'collection.show', [
            'page' => $page,
            'collection' => $page->collection,
            'items' => $page->items,
            'previous' => null,
            'next' => null,
            'feedUrl' => 'http://127.0.0.1/c/Co11ection01/feed.atom',
            'noindex' => true,
        ]);
        $this->assertSame(['my <notes>'], self::texts($html, '//main//h2/bdi'));
        $this->assertStringContainsString('<div class="desc" dir="auto">&lt;script&gt;x&lt;/script&gt;'."\n".'second</div>', $html);
        $this->assertStringNotContainsString('<script>x', $html);
        $this->assertSame(['anyone with the link'], self::texts($html, '//main//p[@class="meta"]/bdi[last()]'));
        $this->assertStringContainsString('<meta name="robots" content="noindex, nofollow">', $html);
        $this->assertSame(1, self::nodes($html, '//link[@rel="alternate" and @type="application/atom+xml" and @href="http://127.0.0.1/c/Co11ection01/feed.atom"]'));
        $this->assertSame(['item <one>'], self::texts($html, '//ol[contains(@class, "plist")]/li/a[@class="t"]'));
        $this->assertSame(['see <this>'], self::texts($html, '//ol[contains(@class, "plist")]/li/p[@class="snip"]'));
        $this->assertSame(1, self::nodes($html, '//ol[contains(@class, "plist")]/li/p[contains(@class, "untitled")]'));
        $this->assertStringNotContainsString('Gone00000001', $html);
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/c/Co11ection01/report"]'));
        $this->assertStringNotContainsString('/account/collections/', $html);
    }

    public function test_trending_numbers_its_items_and_stats_keep_charts_left_to_right(): void
    {
        $trending = TrendingPage::fromArray(['computed_at' => '2026-11-04T10:00:00Z', 'items' => [
            ['rank' => 1, 'score' => 12.5, 'uniques' => 40, 'paste' => self::paste()],
        ]], 50);
        $html = $this->page('/trending', 'trending', ['trending' => $trending]);
        $this->assertSame(1, self::nodes($html, '//ol[contains(@class, "numbered")]/li'));
        $this->assertStringContainsString('40', implode(' ', self::texts($html, '//ol[contains(@class, "numbered")]/li/p[@class="m"]')));
        $this->assertSame(1, self::nodes($html, '//nav[contains(@class, "tabs")]//a[@aria-current="page" and @href="http://127.0.0.1/trending"]'));
        $days = [];
        for ($day = 1; $day <= 30; $day++) {
            $days[] = ['day' => '2026-10-'.mb_str_pad((string) $day, 2, '0', STR_PAD_LEFT), 'pastes' => $day];
        }
        $stats = PublicStats::fromArray([
            'days' => $days,
            'syntaxes' => [['id' => 'python', 'name' => 'Py<thon>', 'pastes' => 8], ['id' => 'rust', 'name' => 'Rust', 'pastes' => 2]],
            'totals' => ['active_pastes' => 100, 'public_pastes' => 60, 'pastes_last_24h' => 3, 'pastes_30d' => 465, 'collections' => 4],
            'kinds' => [['kind' => 'text', 'pastes' => 20], ['kind' => 'code', 'pastes' => 5], ['kind' => 'mixed', 'pastes' => 0], ['kind' => 'data', 'pastes' => 0], ['kind' => 'log', 'pastes' => 0], ['kind' => 'diff', 'pastes' => 0], ['kind' => 'markdown', 'pastes' => 0], ['kind' => 'art', 'pastes' => 1]],
            'kinds_pending' => 3,
            'computed_at' => '2026-11-04T10:00:00Z',
        ], 12);
        $page = $this->page('/stats', 'stats', ['stats' => $stats], locale: 'ar');
        $this->assertStringContainsString('<html lang="ar" dir="rtl"', $page);
        $this->assertSame(1, self::nodes($page, '//div[@class="chart" and @data-scroll-box and @tabindex="0" and @role="region"]/pre[@dir="ltr" and @aria-hidden="true"]'));
        $this->assertStringContainsString('<bdi>Py&lt;thon&gt;</bdi>', $page);
        $this->assertStringContainsString('<span class="bar-fill">'.str_repeat('#', 40).'</span>', $page);
        $this->assertStringContainsString('<span class="bar-fill">'.str_repeat('#', 10).'</span><span class="bar-track">'.str_repeat('.', 30).'</span>', $page);
        $this->assertSame(8, preg_match_all('#<a href="http://127\.0\.0\.1/archive/kind/[a-z]+">#', $page));
        $english = $this->page('/stats', 'stats', ['stats' => $stats]);
        $this->assertStringContainsString('3 more pastes are still being checked.', $english);
    }

    public function test_the_verify_page_lists_every_asset_for_the_client_check(): void
    {
        $manifest = IntegrityManifest::parse((string) json_encode([
            'version' => 'r3', 'commit' => str_repeat('a', 40), 'built_at' => '2026-11-01T00:00:00Z',
            'assets' => [['path' => '/build/assets/e2e-abc.js', 'sha256' => str_repeat('b', 64), 'sri' => 'sha384-'.str_repeat('A', 64)]],
            'digest' => str_repeat('c', 64),
        ]));
        $this->assertNotNull($manifest);
        $html = $this->page('/verify', 'pages.verify', ['manifest' => $manifest, 'assets' => $manifest->assets, 'digestValid' => false]);
        $this->assertSame(1, self::nodes($html, '//tr[@data-verify-path="/build/assets/e2e-abc.js" and @data-sha256="'.str_repeat('b', 64).'" and @data-sri="sha384-'.str_repeat('A', 64).'"]//*[@data-verify-result]'));
        $this->assertStringContainsString('git checkout '.str_repeat('a', 40), $html);
        $missing = $this->page('/verify', 'pages.verify', ['manifest' => null, 'assets' => [], 'digestValid' => false]);
        $this->assertSame(0, self::nodes($missing, '//tr[@data-verify-path]'));
    }

    public function test_rich_lines_escape_text_keep_only_trusted_markup_and_never_wrap_inside_a_bracket_label(): void
    {
        $html = Format::rich('public.meta.forked_from', [
            'paste' => new HtmlString('<a href="/p/x">x</a>'),
            'revision' => "\u{E000}0\u{E001}<b>",
        ])->toHtml();
        $this->assertSame('a copy of <a href="/p/x">x</a>, version 0&lt;b&gt;', $html);
        $label = Format::rich('public.contact.unset', ['report' => '<i>x</i>'])->toHtml();
        $this->assertStringContainsString('<span class="nowrap">[ &lt;i&gt;x&lt;/i&gt; ]</span>', $label);
        app()->setLocale('tr');
        $this->assertStringContainsString('<span class="nowrap">[ anahtarı gizle ]</span>', Format::rich('public.e2e.link_warning')->toHtml());
    }
}
