<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AdminRound7Test extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const PASTE = 'Ab3dE5gH9jK1';

    private const ATT = '0123456789abcdef0123456789abcdef';

    protected function setUp(): void
    {
        parent::setUp();
        $this->coreService('GET /mod/stats', Http::response(self::statsJson()));
    }

    /** @return array<string, mixed> */
    private static function review(string $state = 'review'): array
    {
        return [
            'paste' => self::pasteJson(), 'att' => self::ATT, 'position' => 0, 'state' => $state, 'hold_reason' => $state === 'review' ? 'document' : null,
            'w' => 800, 'h' => 600, 'alt' => 'a receipt', 'variants' => ['thumb', 'display'], 'created_at' => '2026-11-01T09:00:00Z', 'reports' => 2,
        ];
    }

    /** @return array<string, mixed> */
    private static function crew(string $tag = 'ink'): array
    {
        return ['crew_id' => '0199a2b4-0000-7000-8000-0000000000e1', 'tag' => $tag, 'name' => 'Ink Club', 'description' => '', 'members' => 2, 'created_at' => '2026-10-01T09:00:00Z', 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'];
    }

    /** @return array<string, mixed> */
    private static function ref(string $username): array
    {
        return ['username' => $username, 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => ['tag' => 'ink']];
    }

    public function test_held_photos_are_reviewed_with_a_reason_and_every_decision_is_audited(): void
    {
        $this->coreService('GET /mod/photos', Http::response(['items' => [self::review()], 'next' => null]));
        $this->coreService('GET /mod/photos/'.self::PASTE.'/0', Http::response(self::review()));
        $this->coreService('GET /pastes/'.self::PASTE.'/photos/0/display', Http::response("\xFF\xD8\xFFjpeg", 200, ['Content-Type' => 'image/jpeg']));
        $this->get('/admin/photos')->assertNotFound();
        $this->signIn($this->staff());
        $this->get('/admin/photos')->assertOk()->assertViewHas('items');
        $this->get('/admin/photos/'.self::PASTE.'/0')->assertOk()->assertViewHas('sources', ['thumb' => '/admin/photos/'.self::PASTE.'/0/thumb', 'display' => '/admin/photos/'.self::PASTE.'/0/display']);
        $image = $this->get('/admin/photos/'.self::PASTE.'/0/display')->assertOk()->assertHeader('Content-Security-Policy', "default-src 'none'; sandbox");
        $this->assertSame([], $image->headers->getCookies());
        $this->coreService('GET /pastes/'.self::PASTE.'/photos/0/thumb', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/admin/photos/'.self::PASTE.'/0/thumb')->assertNotFound();

        $this->post('/admin/photos/'.self::PASTE.'/0/approve', ['reason' => ''])->assertRedirect('/admin/photos/'.self::PASTE.'/0');
        $this->post('/admin/photos/'.self::PASTE.'/0/remove', ['reason' => 'personal data'])->assertRedirect('/admin/photos/'.self::PASTE.'/0');
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/photos/'.self::PASTE.'/0/approve'));

        $this->coreService('POST /mod/photos/'.self::PASTE.'/0/approve', Http::response(['photo' => ['state' => 'public']]));
        $this->post('/admin/photos/'.self::PASTE.'/0/approve', ['reason' => 'a normal receipt'])->assertRedirect('/admin/photos')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['reason' => 'a normal receipt'], $this->serviceRequests('core', 'POST /mod/photos/'.self::PASTE.'/0/approve')[0]->data());
        $this->coreService('POST /mod/photos/'.self::PASTE.'/0/remove', Http::response(['error' => ['code' => 'closed', 'message' => 'x']], 409));
        $this->post('/admin/photos/'.self::PASTE.'/0/remove', ['reason' => 'personal data', 'confirm' => '1'])->assertRedirect('/admin/photos/'.self::PASTE.'/0')->assertSessionHasErrors();
        $this->assertSame(['admin.photo.approve'], array_values(array_filter($this->auditActions(), static fn (string $action): bool => str_starts_with($action, 'admin.photo.'))));
        $this->get('/admin/photos/'.self::PASTE.'/32')->assertNotFound();
    }

    public function test_a_reported_protected_photo_reaches_staff_through_its_review_token(): void
    {
        $paste = self::pasteJson(['title' => '', 'visibility' => 'unlisted', 'encrypted' => true, 'photo_count' => 1, 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]);
        $id = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';
        $report = self::reportJson(['id' => $id, 'att_id' => self::ATT, 'reporter_id' => null]);
        $token = str_repeat('T', 92);
        $cap = str_repeat('C', 72);
        $this->coreService('GET /mod/reports/'.$id, Http::response(['report' => $report, 'paste' => $paste, 'review_token' => $token]));
        $this->coreService('GET /pastes/'.self::PASTE.'/meta', Http::response(['paste' => $paste, 'viewer' => ['is_owner' => false, 'is_staff' => true, 'can_delete' => true, 'can_comment' => false, 'can_report' => false], 'photos' => ['world' => 'e2e', 'manifest' => str_repeat('M', 80), 'slots' => [['att' => self::ATT, 'position' => 0, 'variants' => ['thumb' => ['cap' => str_repeat('D', 72), 'len' => 4096], 'display' => ['cap' => $cap, 'len' => 65536]]]]]]));
        $this->signIn($this->staff());
        $page = $this->get('/admin/reports/'.$id)->assertOk();
        $this->assertStringContainsString('{"token":"'.$token.'","cap":"'.$cap.'"}', (string) $page->getContent());
        $this->assertStringContainsString('blob:', (string) $page->headers->get('Content-Security-Policy'));
        $this->assertSame([], $this->serviceRequests('core', 'GET /pastes/'.self::PASTE.'/e2e/'.str_repeat('A', 43)));
    }

    public function test_a_review_of_a_protected_paste_or_an_inconsistent_hold_is_refused(): void
    {
        $this->signIn($this->staff());
        $this->coreService('GET /mod/photos/'.self::PASTE.'/0', Http::response(['hold_reason' => null] + self::review()));
        $this->get('/admin/photos/'.self::PASTE.'/0')->assertStatus(503);
        $this->coreService('GET /mod/photos/'.self::PASTE.'/0', Http::response(['paste' => self::pasteJson(['visibility' => 'unlisted'])] + self::review('public')));
        $this->get('/admin/photos/'.self::PASTE.'/0')->assertStatus(503);
    }

    public function test_the_paste_of_the_day_veto_needs_a_reason_and_confirmation_and_is_audited(): void
    {
        $this->coreService('GET /mod/today', Http::response(['day' => '2026-11-08', 'pick' => null, 'candidates' => [['paste' => self::pasteJson(), 'score' => 4.5]]]));
        $this->signIn($this->staff());
        $this->get('/admin/today')->assertOk()->assertViewHas('day', '2026-11-08');
        $this->post('/admin/today/veto', ['reason' => 'off-topic'])->assertRedirect('/admin/today')->assertSessionHasErrors();
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/today/veto'));
        $this->coreService('POST /mod/today/veto', Http::response(['error' => ['code' => 'closed', 'message' => 'x']], 409));
        $this->post('/admin/today/veto', ['reason' => 'off-topic', 'confirm' => '1'])->assertRedirect('/admin/today')->assertSessionHasErrors();
        $errors = session('errors');
        $this->assertInstanceOf(ViewErrorBag::class, $errors);
        $this->assertContains($this->lang('admin.today.closed'), $errors->all());
        $this->coreService('POST /mod/today/veto', Http::response(['pick' => ['day' => '2026-11-07', 'state' => 'removed', 'paste' => null, 'score' => 3, 'head' => [], 'photo' => null]]));
        $this->post('/admin/today/veto', ['reason' => 'off-topic', 'confirm' => '1'])->assertRedirect('/admin/today')->assertSessionHas('notice.type', 'ok');
        $this->assertContains('admin.today.veto', $this->auditActions());
        $this->assertSame('2026-11-07', $this->dbValue("SELECT target_id FROM admin_audit WHERE action = 'admin.today.veto'"));
        $this->coreService('GET /mod/today', Http::response(['day' => '2026-02-30', 'pick' => null, 'candidates' => []]));
        $this->get('/admin/today')->assertStatus(503);
    }

    public function test_crew_moderation_resets_hides_and_only_admins_remove(): void
    {
        $this->coreService('GET /mod/crews', Http::response(['items' => [self::crew()], 'next' => null]));
        $this->coreService('GET /mod/crews/ink', Http::response(['crew' => self::crew(), 'owner' => self::ref('alice_01'), 'admins' => [], 'reports' => 1]));
        $this->signIn($this->staff());
        $this->get('/admin/crews')->assertOk();
        $this->post('/admin/crews/search', ['tag' => ' INK '])->assertRedirect('/admin/crews/search/ink');
        $this->post('/admin/crews/search', ['tag' => '!'])->assertRedirect('/admin/crews')->assertSessionHasErrors();
        $this->get('/admin/crews/ink')->assertOk()->assertViewHas('reports', 1);
        $this->coreService('GET /mod/crews/zz', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/admin/crews/zz')->assertNotFound();

        $this->post('/admin/crews/ink/reset-name', ['reason' => 'slur'])->assertSessionHasErrors();
        $this->post('/admin/crews/ink/explode', ['reason' => 'x', 'confirm' => '1'])->assertNotFound();
        $this->post('/admin/crews/ink/remove', ['reason' => 'spam ring', 'confirm' => '1'])->assertForbidden();
        $this->coreService('POST /mod/crews/ink/reset-tag', Http::response(['tag' => 'crew1']));
        $this->post('/admin/crews/ink/reset-tag', ['reason' => 'impersonates staff', 'confirm' => '1'])->assertRedirect('/admin/crews/crew1');
        $this->assertSame(['reason' => 'impersonates staff'], $this->serviceRequests('core', 'POST /mod/crews/ink/reset-tag')[0]->data());
        $this->assertSame([], $this->serviceRequests('core', 'POST /mod/crews/ink/remove'));
        $this->assertContains('admin.crew.reset_tag', $this->auditActions());
    }
}
