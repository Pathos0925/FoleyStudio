package com.foleyrec.app.ui

import android.app.Application
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.foleyrec.app.data.Project
import com.foleyrec.app.data.ProjectStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class ProjectListUi(
    val projects: List<Project> = emptyList(),
    val loaded: Boolean = false,
    /** A video is being probed / copied in. */
    val importing: Boolean = false,
    val message: String? = null,
)

class ProjectListViewModel(app: Application) : AndroidViewModel(app) {
    private val store = ProjectStore(app)
    private val _ui = MutableStateFlow(ProjectListUi())
    val ui: StateFlow<ProjectListUi> = _ui.asStateFlow()

    init {
        refresh()
    }

    fun refresh() {
        viewModelScope.launch {
            val projects = withContext(Dispatchers.IO) { store.list() }
            _ui.value = _ui.value.copy(projects = projects, loaded = true)
        }
    }

    fun createFrom(uri: Uri, onCreated: (Project) -> Unit) {
        if (_ui.value.importing) return
        _ui.value = _ui.value.copy(importing = true)
        viewModelScope.launch {
            try {
                val project = store.create(uri)
                _ui.value = _ui.value.copy(importing = false, projects = listOf(project) + _ui.value.projects)
                onCreated(project)
            } catch (e: Exception) {
                _ui.value = _ui.value.copy(importing = false, message = "Couldn't open that video: ${e.message ?: "unknown error"}")
            }
        }
    }

    fun rename(project: Project, name: String) {
        if (name.isBlank()) return
        viewModelScope.launch {
            withContext(Dispatchers.IO) { store.load(project.id)?.let { store.save(it.copy(name = name.trim())) } }
            refresh()
        }
    }

    fun delete(project: Project) {
        viewModelScope.launch {
            withContext(Dispatchers.IO) { store.delete(project) }
            refresh()
        }
    }

    fun messageShown() {
        _ui.value = _ui.value.copy(message = null)
    }
}
