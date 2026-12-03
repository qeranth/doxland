<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use App\Auth\Authenticator;
use App\Http\Controllers\Admin\BulkController;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ModerationRound3Test extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const APPEAL = '0199a2b4-0000-7000-8000-0000000a0001';

    private const PASTE = 'Ab3dE5gH9jK1';

    /** @param array<string, mixed> $routes */
    private function fake(array $routes): void
    {
        Http::fake($routes + [
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson() + ['open_appeals' => 2, 'hidden_collections' => 1]),
            self::CORE.'/mod/notes*' => Http::response(['items' => [], 'next' => null]),
        ]);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function appealJson(array $overrides = []): array
    {
        return $overrides + [
            'id' => self::APPEAL, 'paste_id' => self::PASTE, 'owner_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'owner_name' => 'alice_01',
            'against' => 'hidden', 'reason' => 'please look again at this', 'status' => 'open', 'created_at' => '2026-10-31T09:00:00Z',
            'decided_at' => null, 'decided_by' => null, 'decided_by_name' => null, 'decision_note' => '',
        ];
    }

    public function test_appeals_queue_detail_and_decisions_are_audited(): void
    {
        $this->fake([
            self::CORE.'/mod/appeals?*' => Http::response(['items' => [self::appealJson()], 'next' => null]),
            self::CORE.'/mod/appeals/'.self::APPEAL.'/decide' => Http::response([
                'appeal' => self::appealJson(['status' => 'granted', 'decided_at' => '2026-10-31T10:00:00Z', 'decided_by' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', 'decided_by_name' => 'mod_one']),
                'paste' => self::pasteJson(),
            ]),
            self::CORE.'/mod/appeals/'.self::APPEAL => Http::response(['appeal' => self::appealJson(), 'paste' => self::pasteJson(['status' => 'hidden', 'status_changed_at' => '2026-10-31T08:00:00Z']), 'reports' => [], 'flags' => []]),
            self::CORE.'/mod/pastes/'.self::PASTE => Http::response(['paste' => self::pasteJson(), 'preview' => null, 'reports' => [], 'flags' => []]),
        ]);
        $this->signIn($this->staff());
        $this->get('/admin/appeals')->assertOk()->assertViewHas('status', 'open');
        $this->get('/admin/appeals/status/granted')->assertStatus(503);
        $this->get('/admin/appeals/status/bogus')->assertNotFound();
        $this->get('/admin/appeals/'.self::APPEAL)->assertOk()->assertViewHas('appeal');

        $this->post('/admin/appeals/'.self::APPEAL.'/decide', ['decision' => 'grant'])->assertRedirect('/admin/appeals/'.self::APPEAL);
        $this->post('/admin/appeals/'.self::APPEAL.'/decide', ['decision' => 'deny', 'confirm' => '1'])->assertRedirect('/admin/appeals/'.self::APPEAL);
        Http::assertNotSent(static fn (Request $request): bool => str_ends_with($request->url(), '/decide'));
        $this->post('/admin/appeals/'.self::APPEAL.'/decide', ['decision' => 'grant', 'note' => '', 'confirm' => '1'])->assertRedirect('/admin/appeals/'.self::APPEAL);
        Http::assertSent(static fn (Request $request): bool => str_ends_with($request->url(), '/decide') && json_decode($request->body(), true) === ['decision' => 'grant', 'note' => '']);
        $this->assertSame(['admin.appeal.grant'], $this->auditActions());
        $this->assertSame(['paste_id' => self::PASTE, 'restored' => true], $this->auditDetails());
    }

    public function test_notes_are_staff_only_and_audited_without_their_body(): void
    {
        $note = ['id' => '0199a2b4-0000-7000-8000-0000000c0001', 'target_type' => 'paste', 'target_id' => self::PASTE, 'author_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', 'author_name' => 'mod_one', 'body' => 'secret staff note', 'created_at' => '2026-10-31T09:00:00Z'];
        $this->fake([
            self::CORE.'/mod/notes/*/delete' => Http::response(null, 204),
            self::CORE.'/mod/notes' => Http::response(['note' => $note], 201),
        ]);
        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/admin/pastes/'.self::PASTE.'/notes', ['body' => 'x'])->assertNotFound();

        $this->signIn($this->staff());
        $this->post('/admin/pastes/'.self::PASTE.'/notes', ['body' => ''])->assertRedirect('/admin/pastes/'.self::PASTE);
        $this->post('/admin/pastes/'.self::PASTE.'/notes', ['body' => "two\r\nlines"])->assertRedirect('/admin/pastes/'.self::PASTE);
        Http::assertSent(static fn (Request $request): bool => str_ends_with($request->url(), '/mod/notes') && json_decode($request->body(), true) === ['target_type' => 'paste', 'target_id' => self::PASTE, 'body' => "two\nlines"]);
        $this->assertSame(['admin.note.add'], $this->auditActions());
        $this->assertStringNotContainsString('lines', json_encode($this->auditDetails()) ?: '');

        $this->post('/admin/notes/'.$note['id'].'/delete', ['reason' => 'dup', 'target_type' => 'paste', 'target' => self::PASTE])->assertRedirect('/admin/pastes/'.self::PASTE);
        $this->post('/admin/notes/'.$note['id'].'/delete', ['reason' => 'dup', 'confirm' => '1', 'target_type' => 'user', 'target' => '../evil'])->assertRedirect('/admin');
        $this->assertSame(['admin.note.add', 'admin.note.delete'], $this->auditActions());
    }

    public function test_bulk_previews_apply_once_and_purges_need_admin_and_reauth(): void
    {
        $result = static fn (bool $dryRun): array => ['bulk_id' => '0199a2b4-0000-7000-8000-00000000b001', 'action' => 'paste.hide', 'dry_run' => $dryRun, 'results' => [
            ['target' => self::PASTE, 'outcome' => $dryRun ? 'would_apply' : 'applied', 'code' => null],
            ['target' => 'Zz9Yy8Xx7Ww6', 'outcome' => 'skipped', 'code' => 'invalid_transition'],
        ], 'applied' => 1, 'skipped' => 1];
        $this->fake([self::CORE.'/mod/bulk' => Http::sequence()->push($result(true))->push($result(false))]);
        $mod = $this->staff();
        $this->signIn($mod);

        $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => [self::PASTE, self::PASTE], 'reason' => 'spam', 'confirm' => '1'])->assertRedirect('/admin/pastes');
        $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => array_map(static fn (int $i): string => sprintf('P%011d', $i), range(1, 101)), 'reason' => 'spam', 'confirm' => '1'])->assertRedirect('/admin/pastes');
        $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => ['not-an-id'], 'reason' => 'spam', 'confirm' => '1'])->assertRedirect('/admin/pastes');
        $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => [self::PASTE], 'reason' => '', 'confirm' => '1'])->assertRedirect('/admin/pastes')->assertSessionHasErrors(['action' => __('admin.bulk.errors.reason')]);
        $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => [self::PASTE], 'reason' => "two\nlines"])->assertRedirect('/admin/pastes');
        $this->post('/admin/bulk', ['action' => 'report.resolve', 'targets' => [self::PASTE]])->assertRedirect('/admin/pastes');
        Http::assertNotSent(static fn (Request $request): bool => str_ends_with($request->url(), '/mod/bulk'));

        $preview = $this->post('/admin/bulk', ['action' => 'paste.hide', 'targets' => [self::PASTE, 'Zz9Yy8Xx7Ww6'], 'reason' => 'spam']);
        $preview->assertStatus(303);
        $location = (string) $preview->headers->get('Location');
        $this->assertMatchesRegularExpression('#/admin/bulk/[A-Za-z0-9_-]{43}\z#', $location);
        $token = mb_substr($location, -43);
        $this->get('/admin/bulk/'.$token)->assertOk()->assertViewHas('action', 'paste.hide');
        $this->post('/admin/bulk/'.$token.'/apply')->assertRedirect('/admin/bulk/'.$token);
        $this->post('/admin/bulk/'.$token.'/apply', ['confirm' => '1'])->assertRedirect('/admin/bulk/'.$token);
        $this->post('/admin/bulk/'.$token.'/apply', ['confirm' => '1'])->assertRedirect('/admin/bulk/'.$token);
        $calls = [];
        Http::assertSent(function (Request $request) use (&$calls): bool {
            $decoded = str_ends_with($request->url(), '/mod/bulk') ? json_decode($request->body(), true) : null;
            if (is_array($decoded)) {
                $calls[] = $decoded;
            }

            return true;
        });
        $this->assertCount(2, $calls);
        $this->assertTrue($calls[0]['dry_run']);
        $this->assertFalse($calls[1]['dry_run']);
        $this->assertSame([self::PASTE, 'Zz9Yy8Xx7Ww6'], $calls[1]['targets']);
        $this->assertSame(['admin.bulk.preview', 'admin.bulk.apply'], $this->auditActions());
        $this->get('/admin/bulk/'.str_repeat('A', 43))->assertNotFound();

        $this->post('/admin/bulk', ['action' => 'paste.purge', 'targets' => [self::PASTE], 'reason' => 'x', 'confirm' => '1'])->assertNotFound();
        $admin = $this->staff('admin', 'admin_one');
        $this->flushSession();
        $this->signIn($admin, true, false);
        $this->post('/admin/bulk', ['action' => 'paste.purge', 'targets' => [self::PASTE], 'reason' => 'x', 'confirm' => '1'])->assertRedirect('/account/reauth');
        $this->assertCount(2, $calls);
    }

    public function test_bulk_previews_expire(): void
    {
        $this->fake([self::CORE.'/mod/bulk' => Http::response(['bulk_id' => '0199a2b4-0000-7000-8000-00000000b001', 'action' => 'flag.dismiss', 'dry_run' => true, 'results' => [
            ['target' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'outcome' => 'would_apply', 'code' => null],
        ], 'applied' => 1, 'skipped' => 0])]);
        $this->signIn($this->staff());
        $location = (string) $this->post('/admin/bulk', ['action' => 'flag.dismiss', 'targets' => ['0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b'], 'note' => '', 'from' => 'flags'])->headers->get('Location');
        $token = mb_substr($location, -43);
        $this->travelTo(CarbonImmutable::now()->addSeconds(BulkController::TTL + 1));
        $this->withSession([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp(), Authenticator::SECOND_FACTOR_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->get('/admin/bulk/'.$token)->assertNotFound();
        $this->post('/admin/bulk/'.$token.'/apply', ['confirm' => '1'])->assertNotFound();
    }

    public function test_collection_moderation_and_revision_removal(): void
    {
        $collection = ['id' => 'Co11ection01', 'owner_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'owner_name' => 'alice_01', 'title' => 'people', 'description' => '', 'visibility' => 'public', 'status' => 'active', 'items' => 0, 'created_at' => '2026-10-31T09:00:00Z', 'updated_at' => '2026-10-31T09:00:00Z', 'status_changed_at' => null];
        $this->fake([
            self::CORE.'/mod/collections/Co11ection01/hide' => Http::response(['collection' => ['status' => 'hidden', 'status_changed_at' => '2026-10-31T10:00:00Z'] + $collection]),
            self::CORE.'/mod/collections/Co11ection01/remove' => Http::response(['collection' => null]),
            self::CORE.'/mod/collections/Co11ection01?*' => Http::response(['collection' => $collection, 'items' => [], 'reports' => [], 'notes' => [], 'pages' => 1]),
            self::CORE.'/mod/collections?*' => Http::response(['items' => [$collection], 'next' => null]),
            self::CORE.'/mod/pastes/'.self::PASTE.'/revisions/2/remove' => Http::response(['revision' => [
                'paste_id' => self::PASTE, 'revision' => 2, 'current' => false, 'title' => '', 'syntax' => 'text', 'syntax_detected' => false, 'visibility' => 'public',
                'expires_at' => null, 'size_bytes' => 0, 'line_count' => 0, 'changes' => ['content'], 'message' => '', 'created_at' => '2026-10-31T09:00:00Z',
                'superseded_at' => '2026-10-31T10:00:00Z', 'removed' => ['at' => '2026-10-31T11:00:00Z', 'by' => 'staff'], 'e2e' => null,
            ]]),
        ]);
        $this->signIn($this->staff(), true, false);
        $index = $this->get('/admin/collections')->assertOk()
            ->assertDontSee('admin.collections.statuses')
            ->assertSee('<h3>collections / all</h3>', false);
        $this->assertMatchesRegularExpression('~<a href="http://127\.0\.0\.1/admin/collections"\s+aria-current="page"\s*>\[&nbsp;all&nbsp;\]</a>~', (string) $index->getContent());
        $this->assertMatchesRegularExpression('~<a href="http://127\.0\.0\.1/admin/collections/status/active"\s*>\[&nbsp;active&nbsp;\]</a>~', (string) $index->getContent());
        $this->get('/admin/collections/status/active')->assertOk()->assertSee('<h3>collections / active</h3>', false);
        $this->get('/admin/collections/Co11ection01')->assertOk()->assertViewHas('actions', ['hide', 'remove']);
        $this->post('/admin/collections/Co11ection01/hide', ['reason' => 'dox', 'confirm' => '1'])->assertRedirect('/admin/collections/Co11ection01');
        $this->post('/admin/collections/Co11ection01/remove', ['reason' => 'dox', 'confirm' => '1'])->assertRedirect('/account/reauth');
        $this->withSession([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->post('/admin/collections/Co11ection01/remove', ['reason' => 'dox', 'confirm' => '1'])->assertRedirect('/admin/collections');
        $this->post('/admin/pastes/'.self::PASTE.'/revisions/2/remove', ['reason' => 'secret leaked'])->assertRedirect('/admin/pastes/'.self::PASTE);
        $this->post('/admin/pastes/'.self::PASTE.'/revisions/2/remove', ['reason' => 'secret leaked', 'confirm' => '1'])->assertRedirect('/admin/pastes/'.self::PASTE);
        $this->assertSame(['admin.collection.hide', 'admin.collection.remove', 'admin.revision.remove'], $this->auditActions());
    }
}
