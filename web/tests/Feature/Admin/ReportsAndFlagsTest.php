<?php

declare(strict_types=1);

namespace Tests\Feature\Admin;

use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ReportsAndFlagsTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const REPORT = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const FLAG = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    public function test_report_queue_lists_and_paginates_by_status(): void
    {
        $cursor = str_repeat('C', 32);
        Http::fake([self::CORE.'/mod/reports?*' => Http::response(['items' => [self::reportJson(['details' => '<script>alert(1)</script>'])], 'next' => $cursor])]);
        $this->signIn($this->staff());
        $this->get('/admin/reports')
            ->assertOk()
            ->assertSee('<code title="0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b">2e3f4a5b</code>', false)
            ->assertSee('&lt;script&gt;alert(1)&lt;/script&gt;', false)
            ->assertDontSee('<script>alert(1)</script>', false)
            ->assertSee('/admin/reports/status/open/after/'.$cursor, false);
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), '/mod/reports?limit=50&status=open'));
        $this->get('/admin/reports/status/resolved')->assertOk();
        Http::assertSent(fn (Request $request): bool => str_contains($request->url(), 'status=resolved'));
        $this->get('/admin/reports/status/bogus')->assertNotFound();
    }

    public function test_report_detail_and_resolution_is_audited(): void
    {
        Http::fake([
            self::CORE.'/mod/reports/'.self::REPORT => Http::response(['report' => self::reportJson(), 'paste' => self::pasteJson()]),
            self::CORE.'/mod/pastes/Ab3dE5gH9jK1' => Http::response(['paste' => self::pasteJson(), 'preview' => null, 'reports' => [], 'flags' => []]),
            self::CORE.'/mod/reports/'.self::REPORT.'/resolve' => Http::response(['report' => self::reportJson(['status' => 'resolved'])]),
        ]);
        $this->signIn($this->staff());
        $this->get('/admin/reports/'.self::REPORT)->assertOk()->assertSee('casino links')->assertSee('hello world');
        $this->post('/admin/reports/'.self::REPORT.'/resolve', ['status' => 'resolved', 'note' => 'hidden the paste'])
            ->assertStatus(303)->assertRedirect('/admin/reports/'.self::REPORT);
        Http::assertSent(fn (Request $request): bool => str_ends_with($request->url(), '/resolve')
            && $request['status'] === 'resolved' && $request['note'] === 'hidden the paste');
        $this->assertSame(['admin.report.resolve'], $this->auditActions());
    }

    public function test_resolution_validates_status_and_note(): void
    {
        $this->signIn($this->staff());
        $this->post('/admin/reports/'.self::REPORT.'/resolve', ['status' => 'open'])->assertRedirect('/admin/reports/'.self::REPORT);
        $this->post('/admin/reports/'.self::REPORT.'/resolve', ['status' => 'dismissed', 'note' => str_repeat('n', 501)])->assertRedirect('/admin/reports/'.self::REPORT);
        Http::assertNotSent(fn (Request $request): bool => str_ends_with($request->url(), '/resolve'));
        $this->assertSame([], $this->auditActions());
    }

    public function test_an_already_closed_report_is_reported(): void
    {
        Http::fake([self::CORE.'/mod/reports/*/resolve' => Http::response(['error' => ['code' => 'invalid_transition', 'message' => 'x']], 409)]);
        $this->signIn($this->staff());
        $this->post('/admin/reports/'.self::REPORT.'/resolve', ['status' => 'dismissed'])->assertRedirect('/admin/reports/'.self::REPORT);
        $this->assertSame('that item was already closed.', $this->errorFor('action'));
        $this->assertSame([], $this->auditActions());
    }

    public function test_flag_queue_shows_redacted_evidence_and_resolution_is_audited(): void
    {
        Http::fake([
            self::CORE.'/mod/flags?*' => Http::response(['items' => [self::flagJson()], 'next' => null]),
            self::CORE.'/mod/flags/'.self::FLAG => Http::response(['flag' => self::flagJson(['evidence' => [['line' => 3, 'excerpt' => 'AKIA************MPLE'], ['count' => 25, 'sample' => 'a***@example.org']]]), 'paste' => null]),
            self::CORE.'/mod/flags/'.self::FLAG.'/resolve' => Http::response(['flag' => self::flagJson(['status' => 'dismissed'])]),
        ]);
        $this->signIn($this->staff());
        $this->get('/admin/flags')->assertOk()->assertSee('aws access key');
        $this->get('/admin/flags/'.self::FLAG)->assertOk()->assertSee('AKIA************MPLE')->assertSee('a***@example.org')->assertSee($this->t('admin.common.paste_gone'));
        $this->post('/admin/flags/'.self::FLAG.'/resolve', ['status' => 'dismissed', 'note' => 'test key'])->assertRedirect('/admin/flags/'.self::FLAG);
        $this->assertSame(['admin.flag.dismiss'], $this->auditActions());
    }

    public function test_a_malformed_core_answer_is_a_503(): void
    {
        Http::fake([self::CORE.'/mod/flags?*' => Http::response(['items' => [['id' => 'nope']], 'next' => null])]);
        $this->signIn($this->staff());
        $this->get('/admin/flags')->assertStatus(503);
    }
}
