@if ($entry->blocked)
<details class="c-blocked comment depth-{{ max(0, min(3, (int) $entry->depth)) }}">
<summary>{{ __('public.comments.blocked') }} <span class="linkish">[&nbsp;{{ __('public.comments.show') }}&nbsp;]</span></summary>
<x-comment :comment="$entry" :paste="$paste" :viewer="$viewer" :form-token="$commentFormToken ?? null" :can-react="$threadCan" :premium="$threadPremium" />
</details>
@else
@if ($entry->parentId === null && $entry->depth > 1)
<p class="c-placeholder comment depth-{{ max(0, min(3, (int) $entry->depth) - 1) }}">{{ __('public.comments.gone') }}</p>
@endif
<x-comment :comment="$entry" :paste="$paste" :viewer="$viewer" :form-token="$commentFormToken ?? null" :can-react="$threadCan" :premium="$threadPremium" />
@endif
