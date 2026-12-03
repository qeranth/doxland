@use('App\View\Format')
@use('Illuminate\Support\HtmlString')
@php
    $mineEntry = null;
    foreach ($entries as $candidate) {
        if ($candidate->paste->id === $entry->pasteId) {
            $mineEntry = $candidate;
        }
    }
    $state = $entry->state;
    $title = $mineEntry !== null ? Format::title($mineEntry->paste) : '';
@endphp
<div class="cm-mine">
<p>{{ Format::rich('community.contest.your_entry', ['paste' => new HtmlString('<a href="'.e(route('paste.show', ['id' => $entry->pasteId])).'">'.($title === '' ? e($entry->pasteId) : '<bdi dir="auto">'.e($title).'</bdi>').'</a>')]) }} <span class="meta">{{ __('community.contest.entry_states.'.$state) }}</span></p>
@if (in_array($state, ['pending', 'accepted', 'rejected'], true))
<form method="post" action="{{ route('contest.withdraw', ['week' => $week]) }}" class="pform">
@csrf
<div class="acts"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('community.contest.withdraw_confirm') }}</label><x-button>{{ __('community.contest.withdraw') }}</x-button></div>
<p class="hint">{{ __('community.contest.withdraw_hint') }}</p>
</form>
@endif
</div>
