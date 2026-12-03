@use('App\View\Format')
@use('App\View\NameRef')
@props(['pastes', 'columns' => ['title', 'author', 'comments', 'views', 'created'], 'caption' => null, 'empty' => null, 'snippets' => [], 'numbers' => []])
<x-table :rows="count($pastes)" :caption="$caption" :fixed="true" class="paste-list">
<thead>
<tr>
@foreach ($columns as $column)
<th scope="col" class="c-{{ $column }}{{ in_array($column, ['rank', 'comments', 'views', 'viewers', 'size'], true) ? ' num' : '' }}">{{ __('common.columns.'.$column) }}</th>
@endforeach
</tr>
</thead>
<tbody>
@forelse ($pastes as $paste)
@php($tableOwner = in_array('author', $columns, true) ? NameRef::from($paste->ownerRef ?? null, $paste->ownerName, $paste->ownerRank) : null)
<tr{{ NameRef::rowClass($tableOwner) }}>
@foreach ($columns as $column)
@switch($column)
@case('rank')
<td class="c-rank num">{{ Format::digits((int) ($numbers['rank'][$paste->id] ?? 0)) }}</td>
@break
@case('viewers')
<td class="c-viewers num">{{ Format::digits((int) ($numbers['viewers'][$paste->id] ?? 0)) }}</td>
@break
@case('appeal')
<td class="c-appeal nowrap">@if (in_array($paste->status, ['hidden', 'removed'], true))<a href="{{ route('paste.appeal', ['id' => $paste->id]) }}">[&nbsp;{{ __('public.appeal.action') }}&nbsp;]</a>@endif</td>
@break
@case('title')
@php($pasteTitle = Format::title($paste))
@php($pasteMarks = array_keys(array_filter(['e2e' => $paste->encrypted, 'password' => $paste->hasPassword, 'burn' => $paste->burnAfterRead])))
<td class="c-title"><span class="cell"><a class="clip" dir="auto" href="{{ route('paste.show', ['id' => $paste->id]) }}" title="{{ $pasteTitle }}"><bdi>{{ $pasteTitle }}</bdi></a>@foreach ($pasteMarks as $mark)<span class="tag">[{{ __('common.marks.'.$mark) }}]</span>@endforeach</span>@isset($snippets[$paste->id])<span class="snip" dir="auto"><bdi>{{ Format::snippet($snippets[$paste->id]) }}</bdi></span>@endisset</td>
@break
@case('author')
<td class="c-author nowrap"@if ($tableOwner !== null) title="{{ $tableOwner->username }}"@endif>@if ($tableOwner !== null)<x-name :user="$tableOwner" context="list" />@else<span class="meta">{{ __('public.meta.by_anonymous') }}</span>@endif</td>
@break
@case('kind')
<td class="c-kind nowrap"><x-paste-kind :paste="$paste" /></td>
@break
@case('comments')
<td class="c-comments num">{{ Format::digits($paste->commentCount) }}</td>
@break
@case('views')
<td class="c-views num">{{ Format::digits($paste->views) }}</td>
@break
@case('size')
<td class="c-size num"><bdi>{{ Format::size($paste->sizeBytes) }}</bdi></td>
@break
@case('visibility')
<td class="c-visibility nowrap">{{ __('public.visibility.'.$paste->visibility) }}</td>
@break
@case('status')
<td class="c-status nowrap">{{ __('public.status.'.$paste->status) }}</td>
@break
@case('created')
<td class="c-created nowrap"><x-when :at="$paste->createdAt" /></td>
@break
@endswitch
@endforeach
</tr>
@empty
<tr><td colspan="{{ count($columns) }}" class="empty">{{ $empty ?? __('common.no_pastes') }}</td></tr>
@endforelse
</tbody>
</x-table>
