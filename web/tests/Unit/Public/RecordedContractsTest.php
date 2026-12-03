<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Data\ModContest;
use Closure;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class RecordedContractsTest extends TestCase
{
    public const DIRECTORY = __DIR__.'/../../../../docs/contracts/internal';

    public const PARSERS = [
        'GET /internal/v1/mod/contests/{week}' => 'modContest',
    ];

    /** @return iterable<string, array{0: string, 1: string}> */
    public static function recorded(): iterable
    {
        foreach (glob(self::DIRECTORY.'/*.json') ?: [] as $file) {
            $data = json_decode((string) file_get_contents($file), true, 512, JSON_THROW_ON_ERROR);
            if (is_array($data) && is_string($data['route'] ?? null)) {
                yield basename($file) => [$file, $data['route']];
            }
        }
    }

    #[DataProvider('recorded')]
    public function test_every_recorded_core_answer_is_accepted_by_its_parser(string $file, string $route): void
    {
        $data = json_decode((string) file_get_contents($file), true, 512, JSON_THROW_ON_ERROR);
        $this->assertIsArray($data);
        $this->assertSame(200, $data['status'] ?? null, $file);
        $body = $data['body'] ?? null;
        $this->assertIsArray($body);
        $parser = self::PARSERS[$route] ?? null;
        $this->assertIsString($parser, 'no web parser is registered for '.$route);
        $parse = $this->parsers()[$parser];
        $parse($body);
    }

    public function test_the_contest_review_keeps_its_entries_and_held_votes(): void
    {
        $data = json_decode((string) file_get_contents(self::DIRECTORY.'/mod-contest.json'), true, 512, JSON_THROW_ON_ERROR);
        $this->assertIsArray($data);
        $this->assertIsArray($data['body'] ?? null);
        $contest = ModContest::fromArray($data['body']);
        $this->assertNotSame([], $contest->entries);
        foreach ($contest->entries as $entry) {
            $this->assertMatchesRegularExpression('/\A[0-9A-Za-z]{12}\z/', $entry['pasteId']);
            $this->assertGreaterThanOrEqual(0, $entry['votes']);
        }
    }

    /** @return array<string, Closure(array<array-key, mixed>): mixed> */
    private function parsers(): array
    {
        return [
            'modContest' => static fn (array $body): ModContest => ModContest::fromArray($body),
        ];
    }
}
