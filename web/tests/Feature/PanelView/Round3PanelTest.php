<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\WebAuthn\Passkey;
use App\Core\Admin\Data\Report;
use App\Core\Data\Appeal;
use App\Core\Data\Bookmark;
use App\Core\Data\CollectionPage;
use App\Core\Data\Note;
use App\Core\Data\PasteMeta;
use App\Core\Data\Revision;
use App\View\JsonScript;
use Carbon\CarbonImmutable;
use Illuminate\Support\HtmlString;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class Round3PanelTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    private function render(string $view, array $data): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag, 'isAdmin' => true, 'adminCounts' => ['reports' => 1, 'flags' => 2, 'appeals' => 3, 'collections' => 4]])->render();
    }

    /** @param list<array<string, mixed>> $items */
    private static function collectionPage(array $items, bool $owner = true): CollectionPage
    {
        return CollectionPage::fromArray([
            'collection' => self::collection(['items' => count($items)]),
            'viewer' => ['is_owner' => $owner, 'is_staff' => false, 'can_report' => ! $owner],
            'items' => $items,
            'page' => 1,
            'pages' => 1,
        ], 1);
    }

    /**
     * @param  array<string, mixed>|null  $paste
     * @return array<string, mixed>
     */
    private static function item(int $position, ?array $paste): array
    {
        return ['position' => $position, 'paste_id' => 'P0000000000'.$position, 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => $paste];
    }

    private static function passkey(string $id, bool $suspended = false, bool $discoverable = true): Passkey
    {
        return new Passkey(
            id: $id,
            userId: '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            credentialId: 'cred',
            publicKey: 'key',
            algorithm: -7,
            signCount: 3,
            backupEligible: true,
            backedUp: true,
            discoverable: $discoverable,
            passwordless: false,
            transports: ['internal'],
            name: 'laptop <i>',
            createdAt: CarbonImmutable::parse('2026-10-31T09:00:00Z'),
            lastUsedAt: null,
            suspendedAt: $suspended ? CarbonImmutable::parse('2026-11-01T09:00:00Z') : null,
        );
    }

    public function test_the_account_navigation_lists_the_round_three_sections(): void
    {
        $html = $this->render('account.partials.pastes-tabs', ['current' => 'bookmarks']);
        foreach (['/account/pastes', '/account/collections', '/account/bookmarks', '/account/appeals'] as $path) {
            $this->assertStringContainsString('href="http://127.0.0.1'.$path.'"', $html);
        }
        $this->assertMatchesRegularExpression('#\s+aria-current="page"\s*>\[&nbsp;saved&nbsp;\]#', $html);
        $this->assertSame(1, mb_substr_count($html, 'aria-current'));
    }

    public function test_the_collection_manager_moves_and_removes_items_with_guarded_forms(): void
    {
        $page = self::collectionPage([self::item(1, self::paste(['id' => 'P00000000001'])), self::item(2, null)]);
        $html = $this->render('account.collections.show', [
            'page' => $page,
            'collection' => $page->collection,
            'items' => $page->items,
            'visibilities' => PasteMeta::VISIBILITIES,
            'previous' => null,
            'next' => null,
            'values' => [],
        ]);
        $base = 'http://127.0.0.1/account/collections/Co11ection01';
        $this->assertSame(1, mb_substr_count($html, 'name="direction" value="up"'));
        $this->assertSame(1, mb_substr_count($html, 'name="direction" value="down"'));
        $this->assertStringContainsString('action="'.$base.'/items/P00000000001/move"', $html);
        $this->assertStringContainsString('action="'.$base.'/items/P00000000002/remove"', $html);
        $this->assertStringContainsString('no longer available</span> <code class="meta">P00000000002</code>', $html);
        $this->assertStringContainsString('<input type="text" id="paste" name="paste" required maxlength="2048"', $html);
        $this->assertStringContainsString('action="'.$base.'/delete"', $html);
        $this->assertStringContainsString('<input type="checkbox" name="confirm" value="1" required>', $html);
        $this->assertStringContainsString('<textarea id="description" name="description" rows="5" maxlength="1000" data-remaining dir="auto"', $html);
    }

    public function test_bookmarks_of_unreadable_pastes_show_only_their_id(): void
    {
        $html = $this->render('account.bookmarks', [
            'bookmarks' => [
                Bookmark::fromArray(['paste_id' => self::ID, 'created_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste(['title' => 'kept <b>'])]),
                Bookmark::fromArray(['paste_id' => 'Gone00000000', 'created_at' => '2026-10-31T09:00:00Z', 'paste' => null]),
            ],
            'next' => null,
            'first' => true,
        ]);
        $this->assertStringContainsString('kept &lt;b&gt;', $html);
        $this->assertStringContainsString('no longer available to you</span> <code class="meta">Gone00000000</code>', $html);
        $this->assertSame(2, mb_substr_count($html, '<input type="hidden" name="return" value="bookmarks">'));
        $this->assertStringContainsString('action="http://127.0.0.1/p/Gone00000000/unbookmark"', $html);
    }

    public function test_appeals_show_their_outcome_and_the_note_escaped(): void
    {
        $html = $this->render('account.appeals', [
            'appeals' => [Appeal::fromArray(self::appeal(['status' => 'denied', 'decided_at' => '2026-11-01T09:00:00Z', 'decision_note' => '<script>x</script>', 'paste' => self::paste(['status' => 'hidden'])]))],
            'next' => null,
            'first' => true,
        ]);
        $this->assertStringContainsString('<span class="tag-danger">the decision stays</span>', $html);
        $this->assertStringContainsString('&lt;script&gt;x&lt;/script&gt;', $html);
        $this->assertStringNotContainsString('<script>x', $html);
    }

    public function test_passkeys_offer_rename_toggle_and_a_stepped_up_delete(): void
    {
        $html = $this->render('account.passkeys', [
            'passkeys' => [self::passkey('0199a2b4-0000-7000-8000-0000000000a1'), self::passkey('0199a2b4-0000-7000-8000-0000000000a2', true), self::passkey('0199a2b4-0000-7000-8000-0000000000a3', false, false)],
            'max' => 10,
            'atLimit' => false,
            'twoFactorOn' => true,
            'passkeyOptions' => new HtmlString('{"challenge":"x"}'),
            'stepupOptions' => new HtmlString('{"challenge":"y"}'),
            'recoveryCodes' => [],
            'removable' => [true, true, false],
        ]);
        $this->assertStringContainsString('laptop &lt;i&gt;', $html);
        $this->assertSame(2, mb_substr_count($html, '/rename"'));
        $this->assertSame(1, mb_substr_count($html, '/passwordless"'));
        $this->assertSame(2, preg_match_all('#action="http://127\.0\.0\.1/account/passkeys/[0-9a-f-]{36}/delete"#', $html));
        $this->assertStringContainsString($this->t('account.passkeys.last_factor'), $html);
        $this->assertStringContainsString($this->t('account.passkeys.suspended_hint'), $html);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-stepup-options">\{"challenge":"y"\}</script>#', $html);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-passkey-options">\{"challenge":"x"\}</script>#', $html);
        $this->assertSame(3, mb_substr_count($html, 'data-passkey-stepup="doxland-stepup-options"'));
        $this->assertStringContainsString('data-passkey="register"', $html);
        $this->assertStringContainsString('<input type="hidden" name="passkey_response" value="">', $html);
        $this->assertDoesNotMatchRegularExpression('#name="code"[^>]*required#', $html);
        $this->assertStringContainsString('<div data-passkey-panel hidden>', $html);
    }

    public function test_login_and_reauth_offer_a_hidden_passkey_ceremony(): void
    {
        $login = $this->render('account.login', ['passkeyOptions' => new HtmlString('{"challenge":"z"}')]);
        $this->assertStringContainsString('<div class="passkey-panel" data-passkey-panel hidden>', $login);
        $this->assertStringContainsString('action="http://127.0.0.1/login/passkey" class="pform" data-passkey="login"', $login);
        $this->assertStringNotContainsString('data-passkey-panel', $this->render('account.login', ['passkeyOptions' => null]));
        $twoFactor = $this->render('account.login-2fa', ['hasTotp' => false, 'passkeyOptions' => new HtmlString('{}')]);
        $this->assertStringContainsString($this->t('account.login.two_factor_text_recovery'), $twoFactor);
        $this->assertStringContainsString('data-passkey="second-factor"', $twoFactor);
    }

    public function test_the_appeal_decision_needs_a_confirmation_and_names_the_deciding_moderator(): void
    {
        $appeal = Appeal::fromArray(self::appeal(['owner_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'decided_by' => null, 'decided_by_name' => null, 'reason' => "line\n<b>bold</b>"]), true);
        $html = $this->render('admin.appeals.show', [
            'appeal' => $appeal,
            'paste' => PasteMeta::fromArray(self::paste(['status' => 'hidden'])),
            'reports' => [],
            'flags' => [],
            'notes' => [],
            'noteMax' => 1000,
        ]);
        preg_match('#<form method="post" action="http://127\.0\.0\.1/admin/appeals/[^"]+/decide" class="pform">(.*?)</form>#s', $html, $form);
        $this->assertNotEmpty($form);
        $this->assertStringContainsString('<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>', $form[1] ?? '');
        $this->assertStringContainsString('name="decision" value="grant"', $form[1] ?? '');
        $this->assertStringContainsString('name="decision" value="deny"', $form[1] ?? '');
        $this->assertStringContainsString('name="confirm" value="1" required', $form[1] ?? '');
        $this->assertStringContainsString('maxlength="1000"', $form[1] ?? '');
        $this->assertStringContainsString("line\n&lt;b&gt;bold&lt;/b&gt;", $html);
        $this->assertStringContainsString('[&nbsp;back to open appeals&nbsp;]', $html);
    }

    public function test_bulk_previews_list_every_target_and_apply_once(): void
    {
        $data = [
            'token' => str_repeat('T', 43),
            'action' => 'paste.remove',
            'targets' => [self::ID, 'Gone00000000'],
            'reason' => 'spam <wave>',
            'note' => null,
            'bulkId' => '0199a2b4-0000-7000-8000-0000000b0001',
            'preview' => [
                ['target' => self::ID, 'outcome' => 'would_apply', 'code' => null],
                ['target' => 'Gone00000000', 'outcome' => 'skipped', 'code' => 'gone'],
            ],
            'results' => null,
            'applied' => null,
            'skipped' => null,
            'expiresAt' => CarbonImmutable::parse('2026-11-01T10:10:00Z'),
            'needsReauth' => false,
        ];
        $preview = $this->render('admin.bulk.show', $data);
        $this->assertStringContainsString('remove pastes', $preview);
        $this->assertStringContainsString('spam &lt;wave&gt;', $preview);
        $this->assertStringContainsString('[would change]', $preview);
        $this->assertStringContainsString($this->t('admin.bulk.codes.gone'), $preview);
        $this->assertStringContainsString('action="http://127.0.0.1/admin/bulk/'.str_repeat('T', 43).'/apply"', $preview);
        $this->assertStringContainsString('name="confirm" value="1" required', $preview);
        $this->assertStringContainsString('1 would change, 1 would be skipped', $preview);
        $done = $this->render('admin.bulk.show', ['results' => [['target' => self::ID, 'outcome' => 'applied', 'code' => null]], 'applied' => 1, 'skipped' => 0] + $data);
        $this->assertStringNotContainsString('/apply"', $done);
        $this->assertStringContainsString('[changed]', $done);
    }

    public function test_notes_are_escaped_and_their_deletion_needs_a_reason(): void
    {
        $html = $this->render('admin.partials.notes', [
            'notes' => [Note::fromArray(['id' => '0199a2b4-0000-7000-8000-0000000e0001', 'target_type' => 'paste', 'target_id' => self::ID, 'author_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'author_name' => 'mod_one', 'body' => '<img src=x>', 'created_at' => '2026-11-01T09:00:00Z'])],
            'noteTarget' => 'http://127.0.0.1/admin/pastes/'.self::ID.'/notes',
        ]);
        $this->assertStringContainsString('&lt;img src=x&gt;', $html);
        $this->assertStringContainsString('action="http://127.0.0.1/admin/notes/0199a2b4-0000-7000-8000-0000000e0001/delete"', $html);
        $this->assertStringContainsString('name="reason" required maxlength="500"', $html);
        $this->assertStringContainsString('<textarea id="note-body" name="body" rows="3" required maxlength="2000"', $html);
    }

    public function test_a_report_with_a_key_puts_token_and_envelope_into_islands_only(): void
    {
        $report = Report::fromArray(['id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'paste_id' => self::ID, 'comment_id' => null, 'collection_id' => null, 'reason' => 'illegal', 'details' => '', 'reporter_id' => null, 'anonymous' => true, 'status' => 'open', 'created_at' => '2026-10-31T09:00:00Z', 'resolved_at' => null, 'resolved_by' => null, 'resolution_note' => null]);
        $token = str_repeat('k', 177).'A';
        $html = $this->render('admin.reports.show', [
            'report' => $report,
            'paste' => PasteMeta::fromArray(self::paste(['encrypted' => true, 'title' => '', 'syntax' => 'text', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']])),
            'collection' => null,
            'reporterName' => null,
            'reviewToken' => JsonScript::encode($token),
            'reviewEnvelope' => JsonScript::encode('ENV'),
        ]);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-review-token" nonce="[^"]*">"'.$token.'"</script>#', $html);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-review-envelope" nonce="[^"]*">"ENV"</script>#', $html);
        $this->assertSame(1, mb_substr_count($html, $token));
        foreach (['data-e2e-review', 'data-e2e-review-status', 'data-e2e-review-open', 'data-e2e-review-title', 'data-e2e-review-meta', 'id="e2e-review-code"'] as $hook) {
            $this->assertStringContainsString($hook, $html);
        }
    }

    public function test_staff_remove_superseded_revisions_with_a_reason(): void
    {
        $html = $this->render('admin.partials.revisions', [
            'revisions' => [
                Revision::fromArray(self::revision(['revision' => 3, 'current' => true, 'superseded_at' => null, 'changes' => ['content'], 'blob_hash' => str_repeat('a', 64)])),
                Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['title'], 'blob_hash' => str_repeat('b', 64)])),
                Revision::fromArray(self::revision(['revision' => 1, 'title' => '', 'size_bytes' => 0, 'line_count' => 0, 'removed' => ['at' => '2026-11-01T09:00:00Z', 'by' => 'owner'], 'blob_hash' => null])),
            ],
            'paste' => PasteMeta::fromArray(self::paste(['revision' => 3, 'updated_at' => '2026-11-01T10:00:00Z', 'revision_changes' => ['content']])),
            'open' => true,
        ]);
        $this->assertSame(1, mb_substr_count($html, '/remove"'));
        $this->assertStringContainsString('action="http://127.0.0.1/admin/pastes/'.self::ID.'/revisions/2/remove"', $html);
        $this->assertStringContainsString('removed by the author <time', $html);
        $this->assertStringContainsString('<code class="clip" dir="ltr" title="'.str_repeat('b', 64).'">'.str_repeat('b', 12).'</code>', $html);
    }

    /** @param array<string, string|int> $replace */
    private function t(string $key, array $replace = []): string
    {
        $line = __($key, $replace);
        $this->assertIsString($line);

        return e($line);
    }
}
