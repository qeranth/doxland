<x-tabs class="dm-tabs" set="groups" :label="__('community.groups.title')" :items="[
    ['label' => __('community.groups.tabs.groups'), 'url' => url('/groups'), 'current' => $groupsTab === 'groups'],
    ['label' => trim(__('community.groups.tabs.invites', ['count' => is_int($groupsInvites ?? null) && $groupsInvites > 0 ? $groupsInvites : ''])), 'url' => url('/groups/invites'), 'current' => $groupsTab === 'invites'],
]" />
