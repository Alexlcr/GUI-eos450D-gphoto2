use base64::{engine::general_purpose::STANDARD, Engine as _};
use gphoto2::widget::{RadioWidget, ToggleWidget};
use gphoto2::{Camera, Context};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

const CONFIG_KEYS: [&str; 3] = ["iso", "shutterspeed", "aperture"];

/// Réglages additionnels affichés dans la section "Avancé". Ils ne sont
/// exposés que s'ils existent réellement sur le boîtier connecté: certains
/// dépendent du modèle ou du micrologiciel.
const ADVANCED_CONFIG_KEYS: [&str; 6] = [
    "whitebalance",
    "exposurecompensation",
    "picturestyle",
    "meteringmode",
    "drivemode",
    "colorspace",
];

#[derive(Serialize, Clone, Debug)]
pub struct CameraInfo {
    pub model: String,
    pub port: String,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ConfigChoice {
    pub current: String,
    pub choices: Vec<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ConfigChoices {
    pub iso: ConfigChoice,
    pub shutterspeed: ConfigChoice,
    pub aperture: ConfigChoice,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ShotConfig {
    pub label: Option<String>,
    pub iso: Option<String>,
    pub shutterspeed: Option<String>,
    pub aperture: Option<String>,
    pub delay_before_ms: Option<u64>,
    /// Durée d'exposition en secondes si `shutterspeed` est "bulb". Sans ce
    /// champ, une capture en bulb ne se déclencherait jamais (l'appareil
    /// attend un pilotage manuel de l'ouverture/fermeture de l'obturateur).
    pub bulb_secs: Option<u64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct IntervalometerParams {
    pub interval_secs: u64,
    pub count: Option<u32>,
    pub duration_secs: Option<u64>,
    pub save_dir: String,
    pub iso: Option<String>,
    pub shutterspeed: Option<String>,
    pub aperture: Option<String>,
    pub bulb_secs: Option<u64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct RunProgress {
    pub current: usize,
    pub total: usize,
    pub label: String,
    pub file_path: Option<String>,
    pub done: bool,
    pub error: Option<String>,
}

type Reply<T> = oneshot::Sender<Result<T, String>>;

enum CameraRequest {
    Connect(Reply<CameraInfo>),
    Disconnect(Reply<()>),
    GetConfigChoices(Reply<ConfigChoices>),
    GetAdvancedConfigChoices(Reply<HashMap<String, ConfigChoice>>),
    SetConfig {
        name: String,
        value: String,
        reply: Reply<()>,
    },
    CapturePreviewFrame(Reply<String>),
    StopLiveView(Reply<()>),
    CaptureSingle {
        save_dir: String,
        bulb_secs: Option<u64>,
        stop: Arc<AtomicBool>,
        reply: Reply<String>,
    },
    RunSequence {
        shots: Vec<ShotConfig>,
        save_dir: String,
        app: AppHandle,
        stop: Arc<AtomicBool>,
        reply: Reply<()>,
    },
    RunIntervalometer {
        params: IntervalometerParams,
        app: AppHandle,
        stop: Arc<AtomicBool>,
        reply: Reply<()>,
    },
}

/// Handle partagé côté Tauri (async) pour dialoguer avec le thread dédié qui
/// possède l'objet `Camera`. gphoto2 n'est pas conçu pour être piloté depuis
/// plusieurs threads: toutes les opérations caméra transitent par ce canal et
/// s'exécutent séquentiellement sur un unique thread OS.
pub struct CameraHandle {
    tx: mpsc::Sender<CameraRequest>,
    pub stop_flag: Arc<AtomicBool>,
}

impl CameraHandle {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<CameraRequest>();
        thread::spawn(move || camera_thread_main(rx));
        CameraHandle {
            tx,
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn send(&self, req: CameraRequest) -> Result<(), String> {
        self.tx
            .send(req)
            .map_err(|_| "Le thread caméra ne répond plus".to_string())
    }

    pub async fn connect(&self) -> Result<CameraInfo, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::Connect(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn disconnect(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::Disconnect(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn get_config_choices(&self) -> Result<ConfigChoices, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::GetConfigChoices(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn get_advanced_config_choices(&self) -> Result<HashMap<String, ConfigChoice>, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::GetAdvancedConfigChoices(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn set_config(&self, name: String, value: String) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::SetConfig {
            name,
            value,
            reply: tx,
        })?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn capture_preview_frame(&self) -> Result<String, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::CapturePreviewFrame(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn stop_live_view(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::StopLiveView(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn capture_single(&self, save_dir: String, bulb_secs: Option<u64>) -> Result<String, String> {
        // Le drapeau d'arrêt permet d'interrompre une pose bulb manuelle
        // (bouton « Terminer la pose ») sans attendre la fin du compte à rebours.
        self.stop_flag.store(false, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::CaptureSingle {
            save_dir,
            bulb_secs,
            stop: self.stop_flag.clone(),
            reply: tx,
        })?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn run_sequence(
        &self,
        shots: Vec<ShotConfig>,
        save_dir: String,
        app: AppHandle,
    ) -> Result<(), String> {
        self.stop_flag.store(false, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::RunSequence {
            shots,
            save_dir,
            app,
            stop: self.stop_flag.clone(),
            reply: tx,
        })?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn run_intervalometer(
        &self,
        params: IntervalometerParams,
        app: AppHandle,
    ) -> Result<(), String> {
        self.stop_flag.store(false, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::RunIntervalometer {
            params,
            app,
            stop: self.stop_flag.clone(),
            reply: tx,
        })?;
        rx.await.map_err(reply_lost)?
    }

    pub fn stop_running(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

fn reply_lost(_: oneshot::error::RecvError) -> String {
    "Le thread caméra n'a pas répondu".to_string()
}

fn camera_thread_main(rx: mpsc::Receiver<CameraRequest>) {
    let mut state = ActorState::new();
    while let Ok(req) = rx.recv() {
        match req {
            CameraRequest::Connect(reply) => {
                let _ = reply.send(state.connect());
            }
            CameraRequest::Disconnect(reply) => {
                let _ = reply.send(state.disconnect());
            }
            CameraRequest::GetConfigChoices(reply) => {
                let _ = reply.send(state.get_config_choices());
            }
            CameraRequest::GetAdvancedConfigChoices(reply) => {
                let _ = reply.send(state.get_advanced_config_choices());
            }
            CameraRequest::SetConfig { name, value, reply } => {
                let _ = reply.send(state.set_config(&name, &value));
            }
            CameraRequest::CapturePreviewFrame(reply) => {
                let _ = reply.send(state.capture_preview_frame());
            }
            CameraRequest::StopLiveView(reply) => {
                let _ = reply.send(state.stop_live_view());
            }
            CameraRequest::CaptureSingle {
                save_dir,
                bulb_secs,
                stop,
                reply,
            } => {
                let _ = reply.send(state.capture_single(&save_dir, bulb_secs, &stop));
            }
            CameraRequest::RunSequence {
                shots,
                save_dir,
                app,
                stop,
                reply,
            } => {
                let _ = reply.send(state.run_sequence(shots, &save_dir, &app, &stop));
            }
            CameraRequest::RunIntervalometer {
                params,
                app,
                stop,
                reply,
            } => {
                let _ = reply.send(state.run_intervalometer(&params, &app, &stop));
            }
        }
    }
}

/// Tout ce code s'exécute exclusivement sur le thread dédié à la caméra.
struct ActorState {
    context: Context,
    camera: Option<Camera>,
}

impl ActorState {
    fn new() -> Self {
        ActorState {
            context: Context::new().expect("impossible d'initialiser le contexte gphoto2"),
            camera: None,
        }
    }

    fn camera(&self) -> Result<&Camera, String> {
        self.camera
            .as_ref()
            .ok_or_else(|| "Aucun appareil connecté".to_string())
    }

    fn connect(&mut self) -> Result<CameraInfo, String> {
        let mut cameras = self
            .context
            .list_cameras()
            .wait()
            .map_err(|e| format!("Impossible de lister les appareils: {e}"))?;
        let descriptor = cameras
            .next()
            .ok_or_else(|| "Aucun appareil détecté. Vérifiez que le 450D est allumé et branché en USB.".to_string())?;
        let camera = self
            .context
            .get_camera(&descriptor)
            .wait()
            .map_err(|e| format!("Connexion impossible: {e}"))?;
        let info = CameraInfo {
            model: descriptor.model.clone(),
            port: descriptor.port.clone(),
        };
        self.camera = Some(camera);
        Ok(info)
    }

    fn disconnect(&mut self) -> Result<(), String> {
        if self.camera.is_some() {
            let _ = self.stop_live_view();
        }
        self.camera = None;
        Ok(())
    }

    fn get_config_choices(&self) -> Result<ConfigChoices, String> {
        let camera = self.camera()?;
        let mut result = ConfigChoices::default();
        for key in CONFIG_KEYS {
            let choice = self.read_config_choice(camera, key)?;
            match key {
                "iso" => result.iso = choice,
                "shutterspeed" => result.shutterspeed = choice,
                "aperture" => result.aperture = choice,
                _ => unreachable!(),
            }
        }
        Ok(result)
    }

    fn get_advanced_config_choices(&self) -> Result<HashMap<String, ConfigChoice>, String> {
        let camera = self.camera()?;
        let mut result = HashMap::new();
        for key in ADVANCED_CONFIG_KEYS {
            if let Ok(choice) = self.read_config_choice(camera, key) {
                result.insert(key.to_string(), choice);
            }
        }
        Ok(result)
    }

    fn read_config_choice(&self, camera: &Camera, key: &str) -> Result<ConfigChoice, String> {
        let widget = camera
            .config_key::<RadioWidget>(key)
            .wait()
            .map_err(|e| format!("Réglage '{key}' indisponible: {e}"))?;
        let choices: Vec<String> = widget.choices_iter().map(|c| c.to_string()).collect();
        Ok(ConfigChoice {
            current: widget.choice(),
            choices,
        })
    }

    fn set_config(&self, name: &str, value: &str) -> Result<(), String> {
        if !CONFIG_KEYS.contains(&name) && !ADVANCED_CONFIG_KEYS.contains(&name) {
            return Err(format!("Réglage '{name}' non autorisé"));
        }
        let camera = self.camera()?;
        let widget = camera
            .config_key::<RadioWidget>(name)
            .wait()
            .map_err(|e| format!("Réglage '{name}' indisponible: {e}"))?;
        widget
            .set_choice(value)
            .map_err(|e| format!("Valeur '{value}' invalide pour '{name}': {e}"))?;
        camera
            .set_config(&widget)
            .wait()
            .map_err(|e| format!("Impossible d'appliquer '{name}={value}': {e}"))?;
        Ok(())
    }

    fn capture_preview_frame(&self) -> Result<String, String> {
        let camera = self.camera()?;
        let file = camera
            .capture_preview()
            .wait()
            .map_err(|e| format!("Live view indisponible: {e}"))?;
        let data = file
            .get_data(&self.context)
            .wait()
            .map_err(|e| format!("Lecture de la frame impossible: {e}"))?;
        Ok(STANDARD.encode(data))
    }

    /// Éteint explicitement le mode "Canon EOS Viewfinder" (live view) côté
    /// boîtier. Sans cela, la caméra reste bloquée en mode aperçu (écran noir,
    /// réglages qui ne réaffichent plus) quand on arrête simplement de lire
    /// des frames côté logiciel, jusqu'à une déconnexion/reconnexion.
    fn stop_live_view(&self) -> Result<(), String> {
        let camera = self.camera()?;
        if let Ok(widget) = camera.config_key::<ToggleWidget>("viewfinder").wait() {
            widget.set_toggled(false);
            let _ = camera.set_config(&widget).wait();
        }
        Ok(())
    }

    /// Déclenche une mise au point automatique avant la capture. Certains
    /// boîtiers Canon EOS (dont le 450D) ne le font pas automatiquement lors
    /// d'un déclenchement piloté par USB. Si le réglage n'existe pas sur le
    /// modèle connecté, on l'ignore silencieusement.
    fn drive_autofocus(&self, camera: &Camera) {
        if let Ok(widget) = camera.config_key::<ToggleWidget>("autofocusdrive").wait() {
            widget.set_toggled(true);
            if camera.set_config(&widget).wait().is_ok() {
                // Laisse le temps au moteur AF de faire la mise au point
                // avant de déclencher l'obturateur.
                thread::sleep(Duration::from_millis(600));
            }
        }
    }

    /// Télécharge un fichier repéré sur l'appareil (`camera_path`) vers
    /// `save_dir/file_stem.<ext>` et renvoie le chemin local.
    fn download_camera_path(
        &self,
        camera: &Camera,
        camera_path: &gphoto2::file::CameraFilePath,
        save_dir: &str,
        file_stem: &str,
    ) -> Result<String, String> {
        let name = camera_path.name();
        let folder = camera_path.folder();
        let ext = Path::new(name.as_ref())
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg");
        let local_path = Path::new(save_dir).join(format!("{file_stem}.{ext}"));
        camera
            .fs()
            .download_to(folder.as_ref(), name.as_ref(), &local_path)
            .wait()
            .map_err(|e| format!("Téléchargement impossible: {e}"))?;
        Ok(local_path.to_string_lossy().to_string())
    }

    /// Capture une image, la télécharge dans `save_dir` et renvoie le chemin
    /// local. Si `bulb_secs` est fourni, effectue une pose bulb (ouverture
    /// manuelle de l'obturateur pendant la durée indiquée) plutôt qu'une
    /// capture normale.
    fn capture_and_download(
        &self,
        save_dir: &str,
        file_stem: &str,
        bulb_secs: Option<u64>,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        let camera = self.camera()?;
        if let Some(secs) = bulb_secs {
            return self.capture_bulb_and_download(camera, save_dir, file_stem, secs, stop);
        }
        self.drive_autofocus(camera);
        let camera_path = camera
            .capture_image()
            .wait()
            .map_err(|e| format!("Échec du déclenchement: {e}. Vérifiez qu'une carte mémoire est insérée et que la mise au point est possible (éclairage, capuchon retiré)."))?;
        self.download_camera_path(camera, &camera_path, save_dir, file_stem)
    }

    /// Liste tous les dossiers "feuilles" (sans sous-dossier) de l'appareil,
    /// par ex. `/store_00020001/DCIM/100CANON` et `.../101CANON`. Le
    /// renumérotage Canon (un dossier DCIM est limité à 9999 fichiers) peut
    /// faire basculer la prochaine capture dans un nouveau dossier: plutôt
    /// que de deviner lequel est "actif", on surveille tous les candidats.
    fn discover_leaf_folders(&self, camera: &Camera) -> Result<Vec<String>, String> {
        let mut leaves = Vec::new();
        let mut stack = vec![String::from("/")];
        let mut visited = 0;
        while let Some(current) = stack.pop() {
            visited += 1;
            if visited > 64 {
                break;
            }
            let folders: Vec<String> = camera
                .fs()
                .list_folders(&current)
                .wait()
                .map_err(|e| format!("Impossible de lister les dossiers: {e}"))?
                .collect();
            if folders.is_empty() {
                leaves.push(current);
                continue;
            }
            for name in folders {
                let path = if current == "/" {
                    format!("/{name}")
                } else {
                    format!("{current}/{name}")
                };
                stack.push(path);
            }
        }
        Ok(leaves)
    }

    /// Pose bulb: ouvre l'obturateur via le widget `bulb`, attend la durée
    /// demandée, le referme, puis repère le nouveau fichier par différence de
    /// listing avant de le télécharger. L'autofocus n'est pas déclenché
    /// (poses bulb = expositions longues, typiquement en conditions de
    /// faible lumière où l'AF automatique est peu fiable).
    ///
    /// Le drapeau `stop` écourte la pose: l'obturateur est refermé
    /// immédiatement et l'image (exposée plus court que prévu) est tout de
    /// même téléchargée — refermer proprement importe plus que respecter la
    /// durée demandée.
    ///
    /// Note: on évite volontairement `Camera::wait_event`, qui provoque un
    /// plantage natif (segfault) avec ce boîtier/cette version de
    /// libgphoto2 lorsqu'il est appelé pendant/après une pose bulb.
    fn capture_bulb_and_download(
        &self,
        camera: &Camera,
        save_dir: &str,
        file_stem: &str,
        bulb_secs: u64,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        // Borne la durée: le sommeil de la pose n'est pas interruptible, une
        // valeur aberrante (faute de frappe, appel forgé) bloquerait le
        // thread caméra pendant des heures avec l'obturateur ouvert. 2h
        // couvre largement les usages réels (astrophotographie comprise).
        const MAX_BULB_SECS: u64 = 7200;
        if bulb_secs == 0 || bulb_secs > MAX_BULB_SECS {
            return Err(format!(
                "Durée bulb invalide: {bulb_secs}s (doit être entre 1 et {MAX_BULB_SECS}s)"
            ));
        }
        let leaves = self.discover_leaf_folders(camera)?;
        let mut before: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
        for leaf in &leaves {
            let files: std::collections::HashSet<String> = camera
                .fs()
                .list_files(leaf)
                .wait()
                .map_err(|e| format!("Impossible de lister les fichiers: {e}"))?
                .collect();
            before.insert(leaf.clone(), files);
        }

        let result = (|| -> Result<String, String> {
            let open = camera
                .config_key::<ToggleWidget>("bulb")
                .wait()
                .map_err(|e| format!("Mode bulb indisponible sur cet appareil: {e}"))?;
            open.set_toggled(true);
            camera
                .set_config(&open)
                .wait()
                .map_err(|e| format!("Impossible d'ouvrir l'obturateur (bulb): {e}"))?;

            // Sommeil sans aucun appel caméra pendant la pose: c'est le seul
            // point de ce flux qui reste silencieux longtemps, mais
            // contrairement à wait_event, dormir ne peut pas planter.
            // Interruptible pour pouvoir écourter la pose à la demande.
            sleep_interruptible(Duration::from_secs(bulb_secs), stop);

            let close = camera
                .config_key::<ToggleWidget>("bulb")
                .wait()
                .map_err(|e| format!("Impossible de refermer l'obturateur (bulb): {e}"))?;
            close.set_toggled(false);
            camera
                .set_config(&close)
                .wait()
                .map_err(|e| format!("Impossible de refermer l'obturateur (bulb): {e}"))?;

            // La réduction de bruit "pose longue" de Canon (souvent activée
            // par défaut au-delà de 1s d'exposition) traite l'image après la
            // fermeture de l'obturateur pendant une durée pouvant approcher
            // celle de la pose: le délai doit en tenir compte.
            let deadline = Instant::now() + Duration::from_secs(bulb_secs + 60);
            loop {
                thread::sleep(Duration::from_millis(700));
                for leaf in &leaves {
                    let after: Vec<String> = camera
                        .fs()
                        .list_files(leaf)
                        .wait()
                        .map_err(|e| format!("Impossible de lister les fichiers: {e}"))?
                        .collect();
                    let known = &before[leaf];
                    if let Some(new_name) = after.iter().find(|n| !known.contains(*n)) {
                        let ext = Path::new(new_name)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("jpg");
                        let local_path = Path::new(save_dir).join(format!("{file_stem}.{ext}"));
                        camera
                            .fs()
                            .download_to(leaf, new_name, &local_path)
                            .wait()
                            .map_err(|e| format!("Téléchargement impossible: {e}"))?;
                        return Ok(local_path.to_string_lossy().to_string());
                    }
                }
                if Instant::now() >= deadline {
                    return Err(
                        "Aucun fichier détecté après l'exposition bulb (délai dépassé)"
                            .to_string(),
                    );
                }
            }
        })();

        result
    }

    fn capture_single(
        &self,
        save_dir: &str,
        bulb_secs: Option<u64>,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        std::fs::create_dir_all(save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        let stem = format!("capture_{}", timestamp());
        self.capture_and_download(save_dir, &stem, bulb_secs, stop)
    }

    fn apply_shot_config(&self, camera: &Camera, shot: &ShotConfigLike) -> Result<(), String> {
        if let Some(v) = &shot.iso {
            self.set_config("iso", v)?;
        }
        if let Some(v) = &shot.shutterspeed {
            self.set_config("shutterspeed", v)?;
        }
        if let Some(v) = &shot.aperture {
            self.set_config("aperture", v)?;
        }
        let _ = camera;
        Ok(())
    }

    fn run_sequence(
        &self,
        shots: Vec<ShotConfig>,
        save_dir: &str,
        app: &AppHandle,
        stop: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        let camera = self.camera()?;
        let total = shots.len();
        for (index, shot) in shots.into_iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                emit_progress(app, index, total, "Séquence arrêtée", None, true, None);
                return Ok(());
            }
            let label = shot
                .label
                .clone()
                .unwrap_or_else(|| format!("Plan {}", index + 1));
            if let Err(e) = self.apply_shot_config(
                camera,
                &ShotConfigLike {
                    iso: shot.iso.clone(),
                    shutterspeed: shot.shutterspeed.clone(),
                    aperture: shot.aperture.clone(),
                },
            ) {
                emit_progress(app, index, total, &label, None, false, Some(e.clone()));
                return Err(e);
            }
            if let Some(delay) = shot.delay_before_ms {
                sleep_interruptible(Duration::from_millis(delay), stop);
                if stop.load(Ordering::SeqCst) {
                    emit_progress(app, index, total, "Séquence arrêtée", None, true, None);
                    return Ok(());
                }
            }
            let stem = format!("seq_{:03}_{}", index + 1, timestamp());
            match self.capture_and_download(save_dir, &stem, shot.bulb_secs, stop) {
                Ok(path) => emit_progress(app, index + 1, total, &label, Some(path), false, None),
                Err(e) => {
                    emit_progress(app, index, total, &label, None, false, Some(e.clone()));
                    return Err(e);
                }
            }
        }
        emit_progress(app, total, total, "Séquence terminée", None, true, None);
        Ok(())
    }

    fn run_intervalometer(
        &self,
        params: &IntervalometerParams,
        app: &AppHandle,
        stop: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(&params.save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        let camera = self.camera()?;
        self.apply_shot_config(
            camera,
            &ShotConfigLike {
                iso: params.iso.clone(),
                shutterspeed: params.shutterspeed.clone(),
                aperture: params.aperture.clone(),
            },
        )?;

        let start = Instant::now();
        let deadline = params.duration_secs.map(Duration::from_secs);
        let mut taken: u32 = 0;
        let total_hint = params.count.unwrap_or(0) as usize;

        loop {
            if stop.load(Ordering::SeqCst) {
                emit_progress(app, taken as usize, total_hint, "Intervallomètre arrêté", None, true, None);
                return Ok(());
            }
            if let Some(max_count) = params.count {
                if taken >= max_count {
                    break;
                }
            }
            if let Some(d) = deadline {
                if start.elapsed() >= d {
                    break;
                }
            }
            let stem = format!("interval_{:04}_{}", taken + 1, timestamp());
            match self.capture_and_download(&params.save_dir, &stem, params.bulb_secs, stop) {
                Ok(path) => {
                    taken += 1;
                    emit_progress(
                        app,
                        taken as usize,
                        total_hint,
                        "Prise effectuée",
                        Some(path),
                        false,
                        None,
                    );
                }
                Err(e) => {
                    // Une capture ratée (mise au point, obturateur, etc.) ne
                    // doit pas interrompre tout le minutage d'un intervallomètre
                    // potentiellement long: on la journalise et on continue.
                    emit_progress(app, taken as usize, total_hint, "Erreur (capture ignorée)", None, false, Some(e));
                }
            }
            if let Some(max_count) = params.count {
                if taken >= max_count {
                    break;
                }
            }
            sleep_interruptible(Duration::from_secs(params.interval_secs), stop);
        }
        emit_progress(app, taken as usize, total_hint, "Intervallomètre terminé", None, true, None);
        Ok(())
    }
}

/// Petite structure interne pour réutiliser `apply_shot_config` entre
/// séquences (`ShotConfig`) et intervallomètre (`IntervalometerParams`).
struct ShotConfigLike {
    iso: Option<String>,
    shutterspeed: Option<String>,
    aperture: Option<String>,
}

fn sleep_interruptible(total: Duration, stop: &Arc<AtomicBool>) {
    let step = Duration::from_millis(200);
    let mut remaining = total;
    while remaining > Duration::ZERO {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let chunk = if remaining < step { remaining } else { step };
        thread::sleep(chunk);
        remaining = remaining.saturating_sub(chunk);
    }
}

fn emit_progress(
    app: &AppHandle,
    current: usize,
    total: usize,
    label: &str,
    file_path: Option<String>,
    done: bool,
    error: Option<String>,
) {
    let _ = app.emit(
        "capture-progress",
        RunProgress {
            current,
            total,
            label: label.to_string(),
            file_path,
            done,
            error,
        },
    );
}

fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", now.as_millis())
}
