<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Support\Qr\QrRender;
use Illuminate\Console\Command;
use JsonException;

final class QrVectors extends Command
{
    public const PATH = '../docs/vectors/qr.json';

    protected $signature = 'doxland:qr-vectors {--check : Fail when the committed vectors differ from the generated ones}';

    protected $description = 'Generate the shared QR code vectors (docs/vectors/qr.json)';

    /** @return list<string> */
    public static function texts(): array
    {
        $key = static fn (string $label, int $bytes): string => rtrim(strtr(base64_encode(mb_substr(hash('sha256', 'doxland-qr-vector|'.$label, true), 0, $bytes, '8bit')), '+/', '-_'), '=');
        $ids = ['Ab3dE5gH9jK1', 'Zz9Yy8Xx7Ww6', '000000000000', 'q1W2e3R4t5Y6'];

        return [
            'http://a.io',
            'https://x.test/p',
            'https://doxland.test',
            'http://127.0.0.1:21080/p/'.$ids[0],
            'https://doxland.test/p/'.$ids[1],
            'http://localhost:21080/p/'.$ids[2],
            'https://doxland.example.org/p/'.$ids[3],
            'https://doxland.test/p/'.$ids[0].'#k='.$key('k-one', 32),
            'https://doxland.test/p/'.$ids[1].'#k2='.$key('k2-one', 32),
            'https://doxland.test/p/'.$ids[2].'#p2='.$key('p2-one', 16),
            'https://doxland.test/p/'.$ids[2].'#k2='.$key('k2-v6', 32).'&L1-L2',
            'https://paste.doxland.example.org/p/'.$ids[3].'#k2='.$key('k2-v7', 32).'&L1000-L2000',
            'http://localhost:21080/p/'.$ids[3].'#k2='.$key('k2-two', 32).'&h2='.$key('h2-two', 32),
            'https://paste.doxland.example.org/p/'.$ids[0].'#k2='.$key('k2-three', 32).'&h2='.$key('h2-three', 32),
            'https://doxland.test/p/'.$ids[1].'#k2='.$key('k2-four', 32).'&h2='.$key('h2-four', 32).'&L12-L20',
            'https://a-rather-long-host-name-for-vectors.doxland.example.org/p/'.$ids[2].'#k2='.$key('k2-five', 32).'&h2='.$key('h2-five', 32),
            'https://a-rather-long-host-name-for-vectors.doxland.example.org:8443/p/'.$ids[3].'#k2='.$key('k2-six', 32).'&h2='.$key('h2-six', 32).'&L1',
            'https://doxland.test/p/'.$ids[0].'#k2='.$key('k2-seven', 32).'&h2='.$key('h2-seven', 32).'&L100-L200&L300-L400&L500-L600&L700-L800&L900-L999',
            'https://an-even-longer-host-name-chosen-to-reach-version-ten.doxland.example.org:8443/p/'.$ids[1].'#k2='.$key('k2-eight', 32).'&h2='.$key('h2-eight', 32).'&L9-L99',
        ];
    }

    /** @return array{ecc: string, quiet_zone: int, cases: list<array{text: string, version: int, mask: int, matrix: list<string>}>} */
    public static function vectors(): array
    {
        return [
            'ecc' => 'M',
            'quiet_zone' => QrRender::QUIET_ZONE,
            'cases' => array_map(static fn (string $text): array => QrRender::encode($text)->vector(), self::texts()),
        ];
    }

    /** @throws JsonException */
    public static function document(): string
    {
        return json_encode(self::vectors(), JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR)."\n";
    }

    public function handle(): int
    {
        $path = base_path(self::PATH);
        $document = self::document();
        if ($this->option('check') === true) {
            $current = is_file($path) ? file_get_contents($path) : false;
            if ($current !== $document) {
                $this->error('docs/vectors/qr.json differs from the generator output');

                return self::FAILURE;
            }
            $this->info('docs/vectors/qr.json is up to date');

            return self::SUCCESS;
        }
        if (file_put_contents($path, $document) !== mb_strlen($document, '8bit')) {
            $this->error('could not write docs/vectors/qr.json');

            return self::FAILURE;
        }
        $this->info('wrote docs/vectors/qr.json ('.count(self::texts()).' cases)');

        return self::SUCCESS;
    }
}
