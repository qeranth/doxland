<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class PastesTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const ID = 'Ab3dE5gH9jK1';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    public function test_list_filters_by_status(): void
    {
        Http::fake([self::CORE.'/mod/pastes?*' => Http::response(['items' => [self::pasteJson(['status' => 'hidden'])], 'next' => str_repeat('N', 20)])]);
        $this->signIn($this->staff());
        $this->get('/admin/pastes/status/hidden')->assertOk()->assertSee(self::ID)->assertSee('/admin/pastes/status/hidden/after/'.str_repeat('N', 20), false);
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), 'status=hidden'));
        $this->get('/admin/pastes')->assertOk()->assertSee('/admin/pastes/after/'.str_repeat('N', 20), false);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/mod/pastes?limit=50'));
    }

    public function test_the_unfiltered_list_pages_without_a_status(): void
    {
        Http::fake([self::CORE.'/mod/pastes?*' => Http::response(['items' => [self::pasteJson()], 'next' => null])]);
        $this->signIn($this->staff());
        $this->get('/admin/pastes/after/'.str_repeat('C', 20))->assertOk()->assertSee(self::ID)->assertDontSee('rel="next"', false);
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), 'after='.str_repeat('C', 20)) && ! str_contains($request->url(), 'status='));
        $this->get('/admin/pastes/after/short')->assertNotFound();
    }

    public function test_detail_renders_content_escaped_with_invisible_characters_marked(): void
    {
        $this->fakeDetail(['preview' => ['mode' => 'plain', 'lines' => [[['tx', '<script>alert("x")</script>']], [['tx', "admin\u{202E}txt.exe"]]], 'truncated' => true]]);
        $this->signIn($this->staff());
        $this->get('/admin/pastes/'.self::ID)
            ->assertOk()
            ->assertSee('&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;', false)
            ->assertDontSee('<script>alert("x")</script>', false)
            ->assertSee('[U+202E]')
            ->assertSee($this->t('admin.pastes.preview_truncated'))
            ->assertSee('nice paste');
    }

    public function test_encrypted_and_deleted_pastes_have_no_preview(): void
    {
        $this->fakeDetail(['preview' => ['mode' => 'encrypted']]);
        $this->signIn($this->staff());
        $this->get('/admin/pastes/'.self::ID)->assertOk()->assertSee($this->t('admin.pastes.preview_encrypted'));
    }

    public function test_moderation_needs_a_reason_and_confirmation(): void
    {
        $this->signIn($this->staff());
        $this->post('/admin/pastes/'.self::ID.'/hide', ['reason' => 'spam'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->post('/admin/pastes/'.self::ID.'/hide', ['confirm' => '1'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->post('/admin/pastes/'.self::ID.'/hide', ['confirm' => '1', 'reason' => "two\nlines"])->assertRedirect('/admin/pastes/'.self::ID);
        $this->assertStringContainsString('give a reason', (string) $this->errorFor('action'));
        Http::assertNotSent(fn (Request $request): bool => $request->method() === 'POST');
        $this->assertSame([], $this->auditActions());
    }

    public function test_hide_remove_restore_are_sent_and_audited(): void
    {
        Http::fake([self::CORE.'/mod/pastes/'.self::ID.'/*' => Http::response(['paste' => self::pasteJson()])]);
        $this->signIn($this->staff());
        foreach (['hide', 'remove', 'restore'] as $action) {
            $this->post('/admin/pastes/'.self::ID.'/'.$action, ['reason' => 'reported spam', 'confirm' => '1'])->assertStatus(303)->assertRedirect('/admin/pastes/'.self::ID);
            Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/mod/pastes/'.self::ID.'/'.$action) && $request['reason'] === 'reported spam');
        }
        $this->assertSame(['admin.paste.hide', 'admin.paste.remove', 'admin.paste.restore'], $this->auditActions());
        $this->assertSame(['reason' => 'reported spam'], $this->auditDetails());
    }

    public function test_invalid_transitions_are_explained(): void
    {
        Http::fake([self::CORE.'/mod/pastes/'.self::ID.'/restore' => Http::response(['error' => ['code' => 'invalid_transition', 'message' => 'x']], 409)]);
        $this->signIn($this->staff());
        $this->post('/admin/pastes/'.self::ID.'/restore', ['reason' => 'oops', 'confirm' => '1'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->assertSame($this->t('admin.errors.conflict.invalid_transition'), $this->errorFor('action'));
        $this->assertSame([], $this->auditActions());
    }

    public function test_pin_and_unpin(): void
    {
        Http::fake([
            self::CORE.'/mod/pastes/'.self::ID.'/pin' => Http::response(null, 204),
            self::CORE.'/mod/pastes/'.self::ID.'/unpin' => Http::response(['error' => ['code' => 'not_pinnable', 'message' => 'x']], 409),
        ]);
        $this->signIn($this->staff());
        $this->post('/admin/pastes/'.self::ID.'/pin')->assertRedirect('/admin/pastes/'.self::ID);
        $this->post('/admin/pastes/'.self::ID.'/unpin')->assertRedirect('/admin/pastes/'.self::ID);
        $this->assertSame($this->t('admin.errors.conflict.not_pinnable'), $this->errorFor('action'));
        $this->assertSame(['admin.paste.pin'], $this->auditActions());
    }

    public function test_admin_purge_block_and_ban_creator(): void
    {
        Http::fake([
            self::CORE.'/mod/pastes/'.self::ID.'/purge' => Http::response(['paste' => self::pasteJson()]),
            self::CORE.'/mod/pastes/'.self::ID.'/block' => Http::response(['entries' => [[], []]], 201),
            self::CORE.'/mod/pastes/'.self::ID.'/ban-creator' => Http::response(['ban' => ['id' => '0199a2f0-1c3d-7e5f-8a9b-0c1d2e3f4a5b']], 201),
        ]);
        CarbonImmutable::setTestNow('2026-10-31 09:00:00');
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/pastes/'.self::ID.'/purge', ['reason' => 'doxing', 'confirm' => '1'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->post('/admin/pastes/'.self::ID.'/block', ['reason' => 'doxing', 'confirm' => '1'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->post('/admin/pastes/'.self::ID.'/ban-creator', ['reason' => 'doxing', 'confirm' => '1', 'expires' => '1w'])->assertRedirect('/admin/pastes/'.self::ID);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/ban-creator') && $request['expires_at'] === '2026-11-07T09:00:00Z');
        $this->assertSame(['admin.paste.purge', 'admin.blocklist.add', 'admin.ban.add'], $this->auditActions());

        $this->post('/admin/pastes/'.self::ID.'/ban-creator', ['reason' => 'doxing', 'confirm' => '1', 'expires' => '1y'])->assertRedirect('/admin/pastes/'.self::ID);
        $this->assertCount(3, $this->auditActions());
    }

    public function test_never_expiring_creator_bans_send_null(): void
    {
        Http::fake([self::CORE.'/mod/pastes/'.self::ID.'/ban-creator' => Http::response(['error' => ['code' => 'no_creator_ip', 'message' => 'x']], 409)]);
        $this->signIn($this->staff('admin', 'root_admin'));
        $this->post('/admin/pastes/'.self::ID.'/ban-creator', ['reason' => 'spam', 'confirm' => '1', 'expires' => 'never'])->assertRedirect('/admin/pastes/'.self::ID);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/ban-creator') && array_key_exists('expires_at', $request->data()) && $request['expires_at'] === null);
        $this->assertSame($this->t('admin.errors.conflict.no_creator_ip'), $this->errorFor('action'));
    }

    public function test_comment_moderation_is_audited_and_returns_to_the_paste(): void
    {
        $comment = '0199a2d0-1c3d-7e5f-8a9b-0c1d2e3f4a5b';
        Http::fake([self::CORE.'/mod/comments/'.$comment.'/hide' => Http::response(['comment' => self::commentJson(['status' => 'hidden'])])]);
        $this->signIn($this->staff());
        $this->post('/admin/comments/'.$comment.'/hide', ['reason' => 'rude', 'confirm' => '1', 'paste_id' => self::ID])->assertRedirect('/admin/pastes/'.self::ID);
        $this->assertSame(['admin.comment.hide'], $this->auditActions());
        $this->post('/admin/comments/'.$comment.'/hide', ['reason' => 'rude', 'confirm' => '1', 'paste_id' => '../evil'])->assertNotFound();
        $this->assertContains($this->post('/admin/comments/'.$comment.'/edit', ['reason' => 'rude', 'confirm' => '1', 'paste_id' => self::ID])->getStatusCode(), [404, 405]);
        $this->assertCount(1, $this->auditActions());
    }

    /** @param array<string, mixed> $overrides */
    private function fakeDetail(array $overrides): void
    {
        Http::fake([
            self::CORE.'/mod/pastes/'.self::ID => Http::response($overrides + ['paste' => self::pasteJson(), 'preview' => null, 'reports' => [self::reportJson()], 'flags' => [self::flagJson()]]),
            self::CORE.'/pastes/'.self::ID.'/comments?*' => Http::response(['items' => [self::commentJson()], 'next' => null]),
        ]);
    }
}
