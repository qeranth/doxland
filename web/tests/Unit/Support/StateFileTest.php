<?php

declare(strict_types=1);

namespace Tests\Unit\Support;

use App\Support\StateFile;
use App\Support\StateFileUnavailable;
use PHPUnit\Framework\TestCase;
use RuntimeException;

final class StateFileTest extends TestCase
{
    private string $directory = '';

    protected function setUp(): void
    {
        parent::setUp();
        $this->directory = dirname(__DIR__, 3).'/storage/framework/testing/statefile-'.bin2hex(random_bytes(6));
    }

    protected function tearDown(): void
    {
        if (is_dir($this->directory)) {
            foreach (scandir($this->directory) ?: [] as $entry) {
                if ($entry !== '.' && $entry !== '..') {
                    unlink($this->directory.'/'.$entry);
                }
            }
            rmdir($this->directory);
        }
        parent::tearDown();
    }

    public function test_updates_are_atomic_private_and_read_back(): void
    {
        $file = new StateFile($this->directory.'/core.json');
        $this->assertSame([], $file->read());
        $result = $file->update(static fn (array $state): array => [['n' => 1, 'f' => 0.0], 'written']);
        $this->assertSame('written', $result);
        $this->assertSame(['n' => 1, 'f' => 0.0], $file->read());
        $this->assertSame(0700, fileperms($this->directory) & 0777);
        $this->assertSame(0600, fileperms($this->directory.'/core.json') & 0777);
        $file->update(static fn (array $state): array => [null, null]);
        $this->assertSame(['n' => 1, 'f' => 0.0], $file->read());
        $leftovers = array_filter(scandir($this->directory) ?: [], static fn (string $entry): bool => str_ends_with($entry, '.tmp'));
        $this->assertSame([], $leftovers);
    }

    public function test_hostile_contents_read_as_empty(): void
    {
        $file = new StateFile($this->directory.'/core.json');
        mkdir($this->directory, 0700);
        foreach (['', '{', '[1]', '"x"', str_repeat(' ', StateFile::MAX_BYTES + 1), '{"a":{"b":{"c":{"d":{"e":{"f":{"g":{"h":{"i":1}}}}}}}}}'] as $content) {
            file_put_contents($this->directory.'/core.json', $content);
            $this->assertSame([], $file->read());
        }
        unlink($this->directory.'/core.json');
        symlink('/etc/hostname', $this->directory.'/core.json');
        $this->assertSame([], (new StateFile($this->directory.'/core.json'))->read());
        unlink($this->directory.'/core.json');
    }

    public function test_oversized_state_and_unusable_directories_raise_a_stable_stage(): void
    {
        $file = new StateFile($this->directory.'/core.json');
        try {
            $file->update(static fn (array $state): array => [['blob' => str_repeat('x', StateFile::MAX_BYTES)], null]);
            $this->fail('oversized state written');
        } catch (StateFileUnavailable $exception) {
            $this->assertSame('too_large', $exception->stage);
        }
        mkdir($this->directory.'/blocked', 0700);
        file_put_contents($this->directory.'/blocked/x', 'file');
        try {
            (new StateFile($this->directory.'/blocked/x/state.json'))->update(static fn (array $state): array => [['a' => 1], null]);
            $this->fail('wrote below a file');
        } catch (StateFileUnavailable $exception) {
            $this->assertSame('directory', $exception->stage);
        }
        unlink($this->directory.'/blocked/x');
        rmdir($this->directory.'/blocked');
    }

    public function test_paths_must_be_absolute_json_names(): void
    {
        foreach (['relative.json', '/tmp/../x.txt', '/tmp/UPPER.json', '/tmp/'.str_repeat('a', 40).'.json'] as $path) {
            try {
                new StateFile($path);
                $this->fail('accepted '.$path);
            } catch (RuntimeException) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
