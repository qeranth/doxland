<?php

declare(strict_types=1);

namespace Tests\Feature\View\Concerns;

use App\Core\Data\Intel\Document;
use App\View\DocumentView;
use DOMDocument;
use DOMElement;
use DOMText;
use RuntimeException;

trait RendersDocuments
{
    public const FIXTURE_CODE_URL = '/p/Fixture00001/as/code';

    public const LANGUAGE_NAMES = [
        'text' => 'Plain text', 'bash' => 'Bash', 'batch' => 'Batch', 'c' => 'C', 'clojure' => 'Clojure', 'cpp' => 'C++',
        'csharp' => 'C#', 'css' => 'CSS', 'd' => 'D', 'diff' => 'Diff', 'erlang' => 'Erlang', 'go' => 'Go', 'groovy' => 'Groovy',
        'haskell' => 'Haskell', 'html' => 'HTML', 'java' => 'Java', 'javascript' => 'JavaScript', 'json' => 'JSON',
        'latex' => 'LaTeX', 'lisp' => 'Lisp', 'lua' => 'Lua', 'makefile' => 'Makefile', 'markdown' => 'Markdown',
        'matlab' => 'MATLAB', 'objc' => 'Objective-C', 'ocaml' => 'OCaml', 'pascal' => 'Pascal', 'perl' => 'Perl',
        'php' => 'PHP', 'python' => 'Python', 'r' => 'R', 'regex' => 'Regular expression', 'ruby' => 'Ruby',
        'rust' => 'Rust', 'scala' => 'Scala', 'sql' => 'SQL', 'tcl' => 'Tcl', 'xml' => 'XML', 'yaml' => 'YAML',
    ];

    protected static function fixturePath(string $name = ''): string
    {
        return __DIR__.'/../Fixtures/Intel'.($name === '' ? '' : '/'.$name);
    }

    protected static function fixtureDocument(string $name): Document
    {
        $json = file_get_contents(self::fixturePath($name.'.json'));
        $data = json_decode(is_string($json) ? $json : '', true, 512, JSON_THROW_ON_ERROR);
        if (! is_array($data)) {
            throw new RuntimeException('fixture '.$name.' is not an object');
        }

        return Document::fromArray($data, 10_000, 1_048_576);
    }

    protected static function renderer(bool $wrap = false, bool $numbers = true, ?string $codeUrl = self::FIXTURE_CODE_URL): DocumentView
    {
        return new DocumentView(static fn (string $id): string => self::LANGUAGE_NAMES[$id] ?? $id, $wrap, $numbers, $codeUrl);
    }

    /** @return list<mixed> */
    protected static function tree(string $html): array
    {
        $dom = new DOMDocument;
        $dom->loadHTML('<!DOCTYPE html><html><head><meta charset="utf-8"></head><body>'.$html.'</body></html>', LIBXML_NOERROR | LIBXML_NONET);
        $body = $dom->getElementsByTagName('body')->item(0);
        if ($body === null || $body->firstElementChild === null || $body->childNodes->length !== 1) {
            throw new RuntimeException('the markup is not a single element');
        }

        return self::node($body->firstElementChild);
    }

    /** @return list<mixed> */
    private static function node(DOMElement $element): array
    {
        $attributes = [];
        foreach ($element->attributes as $attribute) {
            $attributes[$attribute->nodeName] = (string) $attribute->nodeValue;
        }
        ksort($attributes, SORT_STRING);
        $out = [$element->tagName, (object) $attributes];
        $text = null;
        foreach ($element->childNodes as $child) {
            if ($child instanceof DOMText) {
                $text = ($text ?? '').$child->data;

                continue;
            }
            if ($text !== null && $text !== '') {
                $out[] = $text;
            }
            $text = null;
            if (! $child instanceof DOMElement) {
                throw new RuntimeException('unexpected '.$child->nodeName.' node');
            }
            $out[] = self::node($child);
        }
        if ($text !== null && $text !== '') {
            $out[] = $text;
        }

        return $out;
    }
}
