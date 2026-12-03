<?php

declare(strict_types=1);

namespace App\Support\Feed;

use Carbon\CarbonImmutable;
use InvalidArgumentException;
use XMLWriter;

final class AtomFeed
{
    public const NAMESPACE = 'http://www.w3.org/2005/Atom';

    public const EMPTY_UPDATED = 1_767_225_600;

    private const INVALID_XML = '/[^\x{9}\x{A}\x{D}\x{20}-\x{D7FF}\x{E000}-\x{FFFD}\x{10000}-\x{10FFFF}]/u';

    private const BIDI = '/[\x{061C}\x{200E}\x{200F}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u';

    private const ABSOLUTE = '#\Ahttps?://[A-Za-z0-9.-]+(?::[0-9]{1,5})?(?:/[A-Za-z0-9._~%/-]*)?\z#';

    /** @var list<FeedEntry> */
    private array $entries = [];

    public function __construct(
        private readonly string $id,
        private readonly string $lang,
        private readonly string $title,
        private readonly string $subtitle,
        private readonly string $selfUrl,
        private readonly string $alternateUrl,
        private readonly string $kindScheme,
        private readonly ?CarbonImmutable $floor = null,
    ) {
        self::url($selfUrl);
        self::url($alternateUrl);
        self::url($kindScheme);
        if (preg_match('/\A[a-z]{2,3}(?:-[A-Za-z0-9]{2,8})*\z/', $lang) !== 1) {
            throw new InvalidArgumentException('Invalid feed language.');
        }
    }

    public function add(FeedEntry $entry): void
    {
        self::url($entry->url);
        if ($entry->authorUrl !== null) {
            self::url($entry->authorUrl);
        }
        $this->entries[] = $entry;
    }

    public function updated(): CarbonImmutable
    {
        $newest = $this->floor;
        foreach ($this->entries as $entry) {
            if ($newest === null || $entry->updated->greaterThan($newest)) {
                $newest = $entry->updated;
            }
        }

        return $newest ?? CarbonImmutable::createFromTimestampUTC(self::EMPTY_UPDATED);
    }

    public function render(): string
    {
        $xml = new XMLWriter;
        $xml->openMemory();
        $xml->setIndent(false);
        $xml->startDocument('1.0', 'UTF-8');
        $xml->startElementNs(null, 'feed', self::NAMESPACE);
        $xml->writeAttribute('xml:lang', $this->lang);
        self::element($xml, 'id', $this->id);
        self::text($xml, 'title', $this->title);
        self::text($xml, 'subtitle', $this->subtitle);
        self::element($xml, 'updated', self::stamp($this->updated()));
        self::link($xml, 'self', 'application/atom+xml', $this->selfUrl);
        self::link($xml, 'alternate', 'text/html', $this->alternateUrl);
        self::element($xml, 'generator', 'doxland');
        foreach ($this->entries as $entry) {
            $xml->startElement('entry');
            self::element($xml, 'id', $entry->id);
            self::text($xml, 'title', $entry->title);
            self::link($xml, 'alternate', 'text/html', $entry->url);
            self::element($xml, 'published', self::stamp($entry->published));
            self::element($xml, 'updated', self::stamp($entry->updated));
            $xml->startElement('author');
            self::element($xml, 'name', $entry->author);
            if ($entry->authorUrl !== null) {
                self::element($xml, 'uri', $entry->authorUrl);
            }
            $xml->endElement();
            $xml->startElement('category');
            $xml->writeAttribute('term', self::clean($entry->category));
            $xml->writeAttribute('label', self::clean($entry->categoryLabel));
            $xml->endElement();
            if ($entry->kind !== null) {
                $xml->startElement('category');
                $xml->writeAttribute('term', self::clean($entry->kind));
                $xml->writeAttribute('scheme', $this->kindScheme);
                $xml->writeAttribute('label', self::clean($entry->kindLabel ?? $entry->kind));
                $xml->endElement();
            }
            self::text($xml, 'summary', $entry->summary);
            $xml->endElement();
        }
        $xml->endElement();
        $xml->endDocument();

        return $xml->outputMemory();
    }

    public static function clean(string $text): string
    {
        if (! mb_check_encoding($text, 'UTF-8')) {
            $text = mb_scrub($text, 'UTF-8');
        }
        $text = preg_replace(self::BIDI, '', $text) ?? '';

        return preg_replace(self::INVALID_XML, "\u{FFFD}", $text) ?? '';
    }

    public static function stamp(CarbonImmutable $time): string
    {
        return $time->utc()->format('Y-m-d\TH:i:s\Z');
    }

    private static function element(XMLWriter $xml, string $name, string $value): void
    {
        $xml->writeElement($name, self::clean($value));
    }

    private static function text(XMLWriter $xml, string $name, string $value): void
    {
        $xml->startElement($name);
        $xml->writeAttribute('type', 'text');
        $xml->text(self::clean($value));
        $xml->endElement();
    }

    private static function link(XMLWriter $xml, string $rel, string $type, string $href): void
    {
        $xml->startElement('link');
        $xml->writeAttribute('rel', $rel);
        $xml->writeAttribute('type', $type);
        $xml->writeAttribute('href', $href);
        $xml->endElement();
    }

    private static function url(string $url): void
    {
        if (preg_match(self::ABSOLUTE, $url) !== 1) {
            throw new InvalidArgumentException('Feed URLs must be absolute.');
        }
    }
}
