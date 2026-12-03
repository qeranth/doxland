@use('App\View\Format')
@php
    $list = array_values($entries);
    $genesis = str_repeat('0', 64);
    $links = 0;
    $breaks = [];
    foreach ($list as $index => $entry) {
        $older = $list[$index + 1] ?? null;
        if ($older !== null) {
            $links++;
            if (! hash_equals($older->hash, $entry->prevHash)) {
                $breaks[] = $entry->seq;
            }
        } elseif (($oldest ?? false) === true) {
            $links++;
            if (! hash_equals($genesis, $entry->prevHash)) {
                $breaks[] = $entry->seq;
            }
        }
    }
    $verified = [];
    if (is_array($result ?? null)) {
        foreach (['web', 'core', 'pay', 'tg'] as $chain) {
            $checked = $result[$chain.'_checked'] ?? null;
            $bad = $result[$chain.'_bad'] ?? null;
            $verified[$chain] = [
                'ok' => ($result[$chain.'_ok'] ?? null) === true,
                'checked' => is_int($checked) && $checked >= 0 ? $checked : 0,
                'bad' => is_int($bad) ? $bad : null,
            ];
        }
    }
@endphp
<x-table :caption="__('admin.audit.chain')" class="kv chain">
<tbody>
<tr>
<th scope="row">{{ __('admin.audit.chain_page') }}</th>
<td>@if ($links === 0)<span class="meta">{{ __('admin.audit.page_empty') }}</span>@elseif ($breaks === [])<span class="notice-ok">[&nbsp;{{ __('admin.audit.result_ok') }}&nbsp;]</span> {{ trans_choice('admin.audit.page_links', $links, ['count' => Format::number($links)]) }}@else<span class="tag-danger">[&nbsp;{{ __('admin.audit.result_broken') }}&nbsp;]</span> {{ __('admin.audit.page_break', ['seq' => implode(', ', array_map(Format::number(...), array_slice($breaks, 0, 5)))]) }}@endif</td>
</tr>
@foreach ($verified as $chain => $outcome)
<tr>
<th scope="row">{{ __('admin.audit.chain_'.$chain) }}</th>
<td>@if ($outcome['ok'])<span class="notice-ok">[&nbsp;{{ __('admin.audit.result_ok') }}&nbsp;]</span> {{ __('admin.audit.result_intact') }}@else<span class="tag-danger">[&nbsp;{{ __('admin.audit.result_broken') }}&nbsp;]</span> {{ $outcome['bad'] === null ? __('admin.audit.result_unreadable') : __('admin.audit.result_bad', ['seq' => Format::number($outcome['bad'])]) }}@endif <span class="meta nowrap">· {{ trans_choice('admin.audit.checked', $outcome['checked'], ['count' => Format::number($outcome['checked'])]) }}</span></td>
</tr>
@endforeach
@if ($verified === [])
<tr>
<th scope="row">{{ __('admin.audit.chain_full') }}</th>
<td><span class="meta">{{ __('admin.audit.not_verified') }}</span></td>
</tr>
@endif
</tbody>
</x-table>
