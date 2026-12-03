<?php

declare(strict_types=1);

namespace App\Support\Qr;

use BaconQrCode\Common\ErrorCorrectionLevel;
use BaconQrCode\Encoder\Encoder;
use BaconQrCode\Encoder\QrCode;
use InvalidArgumentException;

final readonly class QrRender
{
    public const QUIET_ZONE = 4;

    public const MAX_TEXT_BYTES = 2048;

    public const SVG_SCALE = 8;

    private const TEXT = '#\Ahttps?://[\x21-\x7E]+\z#';

    private const PAYMENT = '#\A(?:(?:bitcoin|litecoin|ethereum|solana):|ton://transfer/)?[\x21-\x7E]{26,512}\z#';

    /** @param list<string> $rows */
    private function __construct(
        public string $text,
        public int $version,
        public int $mask,
        public array $rows,
    ) {}

    public static function encode(string $text): self
    {
        if (mb_strlen($text, '8bit') > self::MAX_TEXT_BYTES || preg_match(self::TEXT, $text) !== 1) {
            throw new InvalidArgumentException('QR text must be a printable ASCII http(s) URL.');
        }
        $code = Encoder::encode($text, ErrorCorrectionLevel::M(), Encoder::DEFAULT_BYTE_MODE_ENCODING);

        return new self($text, $code->getVersion()->getVersionNumber(), $code->getMaskPattern(), self::rows($code));
    }

    public static function payment(string $text): self
    {
        if (preg_match(self::PAYMENT, $text) !== 1) {
            throw new InvalidArgumentException('A payment QR code takes a wallet URI or an address.');
        }
        $code = Encoder::encode($text, ErrorCorrectionLevel::M(), Encoder::DEFAULT_BYTE_MODE_ENCODING);

        return new self($text, $code->getVersion()->getVersionNumber(), $code->getMaskPattern(), self::rows($code));
    }

    public function size(): int
    {
        return count($this->rows);
    }

    public function width(): int
    {
        return $this->size() + 2 * self::QUIET_ZONE;
    }

    public function dark(int $x, int $y): bool
    {
        $x -= self::QUIET_ZONE;
        $y -= self::QUIET_ZONE;
        $size = $this->size();

        return $x >= 0 && $y >= 0 && $x < $size && $y < $size && $this->rows[$y][$x] === '1';
    }

    public function unicode(): string
    {
        $width = $this->width();
        $lines = [];
        for ($y = 0; $y < $width; $y += 2) {
            $line = '';
            for ($x = 0; $x < $width; $x++) {
                $top = $this->dark($x, $y);
                $bottom = $this->dark($x, $y + 1);
                $line .= match (true) {
                    $top && $bottom => "\u{2588}",
                    $top => "\u{2580}",
                    $bottom => "\u{2584}",
                    default => ' ',
                };
            }
            $lines[] = $line;
        }

        return implode("\n", $lines);
    }

    public function ascii(): string
    {
        $width = $this->width();
        $lines = [];
        for ($y = 0; $y < $width; $y++) {
            $line = '';
            for ($x = 0; $x < $width; $x++) {
                $line .= $this->dark($x, $y) ? '##' : '  ';
            }
            $lines[] = $line;
        }

        return implode("\n", $lines);
    }

    public function svg(): string
    {
        $width = $this->width();
        $path = '';
        for ($y = 0; $y < $width; $y++) {
            $x = 0;
            while ($x < $width) {
                if (! $this->dark($x, $y)) {
                    $x++;

                    continue;
                }
                $start = $x;
                while ($x < $width && $this->dark($x, $y)) {
                    $x++;
                }
                $run = $x - $start;
                $path .= 'M'.$start.' '.$y.'h'.$run.'v1h-'.$run.'z';
            }
        }
        $pixels = self::SVG_SCALE * $width;

        return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 '.$width.' '.$width.'" width="'.$pixels.'" height="'.$pixels.'" shape-rendering="crispEdges">'
            .'<rect width="'.$width.'" height="'.$width.'" fill="#fff"/><path fill="#000" d="'.$path.'"/></svg>';
    }

    /** @return array{text: string, version: int, mask: int, matrix: list<string>} */
    public function vector(): array
    {
        return ['text' => $this->text, 'version' => $this->version, 'mask' => $this->mask, 'matrix' => $this->rows];
    }

    /** @return list<string> */
    private static function rows(QrCode $code): array
    {
        $matrix = $code->getMatrix();
        $size = $matrix->getWidth();
        if ($size !== $matrix->getHeight() || $size !== 17 + 4 * $code->getVersion()->getVersionNumber()) {
            throw new InvalidArgumentException('Unexpected QR matrix size.');
        }
        $rows = [];
        for ($y = 0; $y < $size; $y++) {
            $row = '';
            for ($x = 0; $x < $size; $x++) {
                $row .= $matrix->get($x, $y) === 1 ? '1' : '0';
            }
            $rows[] = $row;
        }

        return $rows;
    }
}
