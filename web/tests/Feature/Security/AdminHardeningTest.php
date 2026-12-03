<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\FormInput;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AdminHardeningTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const FLAG = '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const ID = 'Ab3dE5gH9jK1';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([
            self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]),
            self::CORE.'/mod/stats' => Http::response(self::statsJson()),
        ]);
    }

    public function test_flag_evidence_shows_bidirectional_and_invisible_characters_as_markers(): void
    {
        Http::fake([
            self::CORE.'/mod/flags/'.self::FLAG => Http::response(['flag' => self::flagJson(['evidence' => [
                ['line' => 3, 'excerpt' => "key = \u{202E}LPMAXE\u{202C}<b>"],
                ['count' => 2, 'sample' => "a\u{200B}dmin"],
            ]]), 'paste' => null]),
        ]);
        $this->signIn($this->staff());
        $html = (string) $this->get('/admin/flags/'.self::FLAG)->assertOk()->getContent();
        $this->assertStringContainsString('key = <span class="t-cc">[U+202E]</span>LPMAXE<span class="t-cc">[U+202C]</span>&lt;b&gt;', $html);
        $this->assertStringContainsString('a<span class="t-cc">[U+200B]</span>dmin', $html);
        $this->assertStringNotContainsString("\u{202E}", $html);
        $this->assertStringNotContainsString("\u{200B}", $html);
    }

    public function test_moderation_reasons_with_bidirectional_controls_are_refused_before_core(): void
    {
        $this->signIn($this->staff());
        foreach (["sp\u{202E}am", "a \u{2066}spam\u{2069} b", "sp\u{200F}am", "sp\u{061C}am", "sp\u{2028}am"] as $reason) {
            $this->post('/admin/pastes/'.self::ID.'/hide', ['reason' => $reason, 'confirm' => '1'])->assertRedirect('/admin/pastes/'.self::ID);
            $this->assertStringContainsString('give a reason', (string) $this->errorFor('action'));
        }
        Http::assertNotSent(static fn (ClientRequest $request): bool => str_contains($request->url(), '/mod/pastes/'.self::ID.'/hide'));
        $this->assertSame([], $this->auditActions());
    }

    public function test_free_text_lines_keep_ordinary_right_to_left_text(): void
    {
        $request = Request::create('/x', 'POST', ['reason' => 'محتوى مزعج', 'note' => "x\u{202D}"]);
        $this->assertSame('محتوى مزعج', FormInput::line($request, 'reason', 1, 500));
        $this->assertNull(FormInput::line($request, 'note', 0, 500));
    }
}
