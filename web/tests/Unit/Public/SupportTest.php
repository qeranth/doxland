<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Support\Logging\JsonLineFormatter;
use App\Support\Metrics;
use App\Support\RequestId;
use App\Support\ViewGrants;
use DateTimeImmutable;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Monolog\Level;
use Monolog\LogRecord;
use PHPUnit\Framework\TestCase;
use RuntimeException;

final class SupportTest extends TestCase
{
    public function test_view_grant_cookies_are_scoped_short_lived_and_validated(): void
    {
        $exp = time() + 60;
        $grant = 'vg1.'.$exp.'.1.'.str_repeat('G', 43);
        $cookie = ViewGrants::cookie('Ab3dE5gH9jK1', $grant, true);
        $this->assertSame(ViewGrants::COOKIE, $cookie->getName());
        $this->assertSame('/p/Ab3dE5gH9jK1', $cookie->getPath());
        $this->assertSame($exp, $cookie->getExpiresTime());
        $this->assertTrue($cookie->isSecure());
        $this->assertTrue($cookie->isHttpOnly());
        $this->assertSame('strict', $cookie->getSameSite());
        $this->assertSame('/p/Ab3dE5gH9jK1', ViewGrants::forget('Ab3dE5gH9jK1', false)->getPath());

        $request = Request::create('/p/Ab3dE5gH9jK1', 'GET', [], [ViewGrants::COOKIE => $grant]);
        $this->assertSame($grant, ViewGrants::get($request, 'Ab3dE5gH9jK1'));
        $this->assertNull(ViewGrants::get($request, '../x'));
        foreach (['vg1.'.(time() - 5).'.1.'.str_repeat('G', 43), 'vg1.'.(time() + 600).'.1.'.str_repeat('G', 43), 'forged', ''] as $bad) {
            $this->assertNull(ViewGrants::get(Request::create('/p/Ab3dE5gH9jK1', 'GET', [], [ViewGrants::COOKIE => $bad]), 'Ab3dE5gH9jK1'));
        }
        foreach ([['../x', $grant], ['Ab3dE5gH9jK1', 'forged']] as [$id, $token]) {
            try {
                ViewGrants::cookie($id, $token, false);
                $this->fail('a cookie was made for '.$id);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_log_lines_keep_only_allowed_fields_and_drop_exception_messages(): void
    {
        $formatter = new JsonLineFormatter;
        $line = $formatter->format(new LogRecord(
            new DateTimeImmutable('2026-10-31T09:00:00.123+00:00'),
            'web',
            Level::Warning,
            "request\nforged",
            [
                'route' => '/p/{id}',
                'status' => 200,
                'ip' => '203.0.113.9',
                'user_id' => '01a1b81a-2df6-723b-9b87-e4f0a84ac1c6',
                'paste_id' => 'Ab3dE5gH9jK1',
                'target_id' => 'Ab3dE5gH9jK1',
                'password' => 'hunter22',
                'content' => 'secret paste',
                'exception' => new RuntimeException('SQLSTATE select * where password = hunter22', 7),
            ],
            ['request_id' => 'abcdef0123456789'],
        ));
        $decoded = json_decode($line, true, 8, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $this->assertSame('2026-10-31T09:00:00.123Z', $decoded['ts']);
        $this->assertSame('warn', $decoded['level']);
        $this->assertSame('web', $decoded['service']);
        $this->assertSame('exception', $decoded['msg']);
        $this->assertSame(RuntimeException::class, $decoded['error_kind']);
        $this->assertSame('7', $decoded['error_code']);
        $this->assertSame('/p/{id}', $decoded['route']);
        $this->assertSame('abcdef0123456789', $decoded['request_id']);
        $this->assertStringNotContainsString('hunter22', $line);
        $this->assertStringNotContainsString('secret paste', $line);
        foreach (['203.0.113.9', '01a1b81a-2df6-723b-9b87-e4f0a84ac1c6', 'Ab3dE5gH9jK1'] as $personal) {
            $this->assertStringNotContainsString($personal, $line);
        }
        $this->assertStringEndsWith("\n", $line);
        $this->assertSame(1, mb_substr_count($line, "\n"));
    }

    public function test_metric_fields_are_fixed_and_label_values_validated(): void
    {
        $this->assertSame('doxland_web_core_calls_total{status_class="2xx"}', Metrics::field('doxland_web_core_calls_total', ['status_class' => '2xx']));
        $this->assertSame('doxland_web_csrf_failures_total', Metrics::field('doxland_web_csrf_failures_total', []));
        foreach ([['nope_total', []], ['doxland_web_core_calls_total', ['status_class' => 'x"}']], ['doxland_web_core_calls_total', ['other' => '2xx']]] as [$name, $labels]) {
            try {
                Metrics::field($name, $labels);
                $this->fail('accepted metric');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_request_ids(): void
    {
        $id = new RequestId;
        $id->set('edge-0123456789abcdef');
        $this->assertSame('edge-0123456789abcdef', $id->value());
        $id->set("bad\r\nid");
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{32}\z/', $id->value());
    }
}
