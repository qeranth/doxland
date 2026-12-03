@use('App\View\Components\Name')
@use('App\View\Format')
@use('App\View\NameRef')
@use('Illuminate\Support\HtmlString')
@php
    $art = $entry->paste;
    $gone = $art->status !== 'active';
    $title = Format::title($art);
    $label = $title === '' ? __('community.inbox.untitled') : $title;
    $chosen = ($vote ?? null) === $art->id;
    $own = ($ownEntry ?? null) === $art->id;
    $artOwner = NameRef::from($art->ownerRef ?? null, $art->ownerName, $art->ownerRank);
    $author = $artOwner !== null
        ? Name::html($artOwner)
        : null;
@endphp
<li @class(['cm-art', 'cm-art-chosen' => $chosen])>
@if ($entry->place !== null)
<p class="cm-place">{{ __('community.contest.place', ['place' => Format::number($entry->place)]) }}@if ($entry->place === 1) <x-badge code="contest_winner" />@endif</p>
@endif
@if ($gone)
<p class="cm-art-box cm-art-gone meta">{{ __('community.contest.removed') }}</p>
@else
<pre class="cm-art-box" dir="ltr" tabindex="0" role="region" aria-label="{{ $label }}">{{ implode("\n", $entry->head) }}</pre>
@endif
<p class="cm-title">@if ($gone)<span class="meta">{{ $label }}</span>@else<a href="{{ route('paste.show', ['id' => $art->id]) }}"><bdi dir="auto">{{ $label }}</bdi></a>@endif</p>
<p class="cm-meta">@if ($author !== null){{ Format::rich('community.contest.by', ['name' => $author]) }}@else{{ __('community.contest.by_anonymous') }}@endif @if ($entry->votes !== null) · {{ trans_choice('community.contest.votes', $entry->votes, ['count' => Format::number($entry->votes)]) }}@endif</p>
@if ($own)
<p class="cm-vote meta">{{ __('community.contest.own_entry') }}</p>
@elseif (($voting ?? false) && ! $gone)
@if ($chosen)
<p class="cm-vote"><span class="cm-voted">[x] {{ __('community.contest.your_vote') }}</span></p>
@elseif ($canVote ?? false)
<form method="post" action="{{ route('contest.vote', ['week' => $week]) }}" class="cm-vote">@csrf<input type="hidden" name="entry" value="{{ $art->id }}"><x-button aria-label="{{ __('community.contest.vote_label', ['title' => $label]) }}">{{ __('community.contest.vote') }}</x-button></form>
@endif
@endif
</li>
