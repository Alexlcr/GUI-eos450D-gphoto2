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

/// Erreur sentinelle: le boîtier a accepté BulbStart sans réellement ouvrir
/// l'obturateur (aucun écho d'exposition). Cause de loin la plus fréquente:
/// l'autofocus — BulbStart équivaut à un appui complet sur le déclencheur,
/// que le reflex refuse tant que la mise au point n'est pas confirmée
/// (objectif en AF visant une scène sans contraste, cas typique des poses
/// longues). Sert aussi de signal interne pour relancer la pose dans une
/// session neuve avant d'abandonner.
const BULB_NOT_STARTED: &str = "Le boîtier n'a pas déclenché la pose bulb. Cause la plus fréquente: \
     l'autofocus ne confirme pas la mise au point — passez l'objectif en MF \
     (mise au point manuelle), ou faites d'abord le point sur un sujet contrasté.";

/// Réglages additionnels affichés dans la section "Avancé". Ils ne sont
/// exposés que s'ils existent réellement sur le boîtier connecté: certains
/// dépendent du modèle ou du micrologiciel.
const ADVANCED_CONFIG_KEYS: [&str; 10] = [
    "whitebalance",
    "exposurecompensation",
    "picturestyle",
    "meteringmode",
    "drivemode",
    "colorspace",
    "flashmode",
    "flashcompensation",
    "whitebalanceadjusta",
    "whitebalanceadjustb",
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
    FlashAvailable(Reply<bool>),
    PopupFlash(Reply<()>),
    FocusAvailable(Reply<bool>),
    SetAutofocus { active: bool, reply: Reply<()> },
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
    tx: mpsc::Sender<(Instant, CameraRequest)>,
    pub stop_flag: Arc<AtomicBool>,
}

impl CameraHandle {
    pub fn new() -> Self {
        // Doit précéder la création du contexte gphoto2 dans le thread
        // caméra: c'est CAMLIBS, lu à l'initialisation de libgphoto2, qui
        // fait charger le pilote ptp2 patché.
        if std::env::var_os("CAMLIBS").is_none() {
            if let Some(dir) = patched_camlibs_dir() {
                std::env::set_var("CAMLIBS", dir);
            }
        }
        let (tx, rx) = mpsc::channel::<(Instant, CameraRequest)>();
        thread::spawn(move || camera_thread_main(rx));
        CameraHandle {
            tx,
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn send(&self, req: CameraRequest) -> Result<(), String> {
        log::trace!("camera request received {:?}", std::mem::discriminant(&req));
        self.tx
            .send((Instant::now(), req))
            .map_err(|_| "Le thread caméra ne répond plus".to_string())
    }

    pub async fn flash_available(&self) -> Result<bool, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::FlashAvailable(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn popup_flash(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::PopupFlash(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn focus_available(&self) -> Result<bool, String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::FocusAvailable(tx))?;
        rx.await.map_err(reply_lost)?
    }

    pub async fn set_autofocus(&self, active: bool) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.send(CameraRequest::SetAutofocus { active, reply: tx })?;
        rx.await.map_err(reply_lost)?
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

    // Note: le drapeau d'arrêt n'est PAS remis à zéro ici mais au moment où
    // le thread caméra commence à traiter la requête (camera_thread_main).
    // Le remettre à l'enfilement effacerait une annulation en cours: une
    // capture cliquée pendant qu'une pose bulb annulée se termine
    // rétablirait stop=false avant que la boucle d'exposition ne l'observe.

    pub async fn capture_single(&self, save_dir: String, bulb_secs: Option<u64>) -> Result<String, String> {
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

fn camera_thread_main(rx: mpsc::Receiver<(Instant, CameraRequest)>) {
    let mut state = ActorState::new();
    while let Ok((queued, req)) = rx.recv() {
        let started = Instant::now();
        let operation = match &req {
            CameraRequest::FlashAvailable(_) | CameraRequest::PopupFlash(_) => "flash",
            CameraRequest::Connect(_) => "connect",
            CameraRequest::Disconnect(_) => "disconnect",
            CameraRequest::CapturePreviewFrame(_) => "preview",
            CameraRequest::CaptureSingle { bulb_secs: Some(_), .. } => "capture_bulb",
            CameraRequest::CaptureSingle { .. } => "capture",
            CameraRequest::RunSequence { .. } => "sequence",
            CameraRequest::RunIntervalometer { .. } => "intervalometer",
            CameraRequest::FocusAvailable(_) => "focus_available",
            CameraRequest::SetAutofocus { .. } => "autofocus",
            CameraRequest::StopLiveView(_) => "stop_preview",
            _ => "configuration_or_run",
        };
        log::debug!("queue start {operation} wait_ms={}", queued.elapsed().as_millis());
        match req {
            CameraRequest::FlashAvailable(reply) => {
                let result = state.camera().map(|camera| camera.config_key::<ToggleWidget>("popupflash").wait().is_ok());
                let _ = reply.send(result);
            }
            CameraRequest::PopupFlash(reply) => {
                let result = state.camera().and_then(|camera| {
                    let widget = camera.config_key::<ToggleWidget>("popupflash").wait()
                        .map_err(|e| format!("Flash intégré indisponible: {e}"))?;
                    widget.set_toggled(true);
                    camera.set_config(&widget).wait()
                        .map_err(|e| format!("Impossible de relever le flash: {e}"))
                });
                log::info!("popup flash result ok={}", result.is_ok());
                let _ = reply.send(result);
            }
            CameraRequest::FocusAvailable(reply) => {
                let result = state.camera().map(|camera| camera.config_key::<ToggleWidget>("autofocusdrive").wait().is_ok());
                let _ = reply.send(result);
            }
            CameraRequest::SetAutofocus { active, reply } => {
                let result = state.camera().and_then(|camera| state.set_autofocus(camera, active));
                let _ = reply.send(result);
            }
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
            // Le drapeau d'arrêt est remis à zéro ici, au début du
            // traitement, et non à l'enfilement: les requêtes étant
            // sérialisées sur ce thread, chaque opération démarre avec un
            // drapeau propre sans pouvoir effacer l'annulation d'une
            // opération encore en cours.
            CameraRequest::CaptureSingle {
                save_dir,
                bulb_secs,
                stop,
                reply,
            } => {
                stop.store(false, Ordering::SeqCst);
                let _ = reply.send(state.capture_single(&save_dir, bulb_secs, &stop));
            }
            CameraRequest::RunSequence {
                shots,
                save_dir,
                app,
                stop,
                reply,
            } => {
                stop.store(false, Ordering::SeqCst);
                let _ = reply.send(state.run_sequence(shots, &save_dir, &app, &stop));
            }
            CameraRequest::RunIntervalometer {
                params,
                app,
                stop,
                reply,
            } => {
                stop.store(false, Ordering::SeqCst);
                let _ = reply.send(state.run_intervalometer(&params, &app, &stop));
            }
        }
        log::debug!("queue done {operation} execution_ms={} total_ms={}", started.elapsed().as_millis(), queued.elapsed().as_millis());
        // Long-running operations are slow by design; only flag the rest.
        if queued.elapsed() > Duration::from_secs(2)
            && !matches!(operation, "preview" | "capture_bulb" | "sequence" | "intervalometer")
        {
            log::warn!("slow camera operation {operation} total_ms={}", queued.elapsed().as_millis());
        }
    }
}

/// Tout ce code s'exécute exclusivement sur le thread dédié à la caméra.
struct ActorState {
    context: Context,
    camera: Option<Camera>,
    preview_active: bool,
}

impl ActorState {
    fn new() -> Self {
        ActorState {
            context: Context::new().expect("impossible d'initialiser le contexte gphoto2"),
            camera: None,
            preview_active: false,
        }
    }

    fn camera(&self) -> Result<&Camera, String> {
        self.camera
            .as_ref()
            .ok_or_else(|| "Aucun appareil connecté".to_string())
    }

    /// Connexion auto-réparante: le 450D se fige parfois au niveau PTP
    /// (fermetures de session rapprochées, veille automatique en pleine
    /// session) — l'énumération USB le voit, mais le premier échange PTP
    /// part en timeout. Dans ce cas, une réinitialisation USB (équivalent
    /// logiciel d'un débranchement/rebranchement) le réveille sans
    /// intervention physique, et on retente une fois.
    fn connect(&mut self) -> Result<CameraInfo, String> {
        let start = Instant::now();
        log::info!("camera connection start");
        let result = self.connect_attempts();
        log::info!("camera connection finished ok={} duration_ms={}", result.is_ok(), start.elapsed().as_millis());
        if let Err(ref e) = result { log::error!("camera connection failed: {e}"); }
        result
    }

    fn connect_attempts(&mut self) -> Result<CameraInfo, String> {
        match self.try_connect() {
            Ok(info) => Ok(info),
            Err(_first_err) => {
                self.camera = None;
                // Même si le reset échoue (périphérique absent ou en cours
                // de ré-énumération — état transitoire observé), une courte
                // attente puis un second essai coûtent peu et rattrapent
                // les faux négatifs.
                let reset_ok = usb_reset_canon();
                thread::sleep(Duration::from_secs(if reset_ok { 5 } else { 2 }));
                self.try_connect().map_err(|e| {
                    if reset_ok {
                        format!("{e} (même après réinitialisation USB du boîtier)")
                    } else {
                        e
                    }
                })
            }
        }
    }

    fn try_connect(&mut self) -> Result<CameraInfo, String> {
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
        // Sonde de santé: l'objet Camera peut se créer alors que le boîtier
        // est figé — seule une vraie lecture de réglage le prouve réactif.
        self.read_config_choice(&camera, "shutterspeed")
            .map_err(|e| format!("L'appareil ne répond pas: {e}"))?;
        let info = CameraInfo {
            model: descriptor.model.clone(),
            port: descriptor.port.clone(),
        };
        log::info!("camera identified model={} port={}", info.model, info.port);
        self.camera = Some(camera);
        Ok(info)
    }

    fn disconnect(&mut self) -> Result<(), String> {
        log::info!("camera disconnect");
        if self.camera.is_some() {
            let _ = self.stop_live_view();
        }
        self.camera = None;
        self.preview_active = false;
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

    fn capture_preview_frame(&mut self) -> Result<String, String> {
        let start = Instant::now();
        let camera = self.camera()?;
        log::trace!("preview capture start");
        let file = camera.capture_preview().wait()
            .map_err(|e| { log::error!("preview capture failed: {e}"); format!("Live view indisponible: {e}") })?;
        let capture = start.elapsed();
        let read = Instant::now();
        let data = file.get_data(&self.context).wait()
            .map_err(|e| format!("Lecture de la frame impossible: {e}"))?;
        let read_time = read.elapsed();
        let encode = Instant::now();
        let encoded = STANDARD.encode(&data);
        log::debug!("preview capture_ms={:.3} read_ms={:.3} encode_ms={:.3} bytes={} total_ms={:.3}",
            capture.as_secs_f64()*1000., read_time.as_secs_f64()*1000.,
            encode.elapsed().as_secs_f64()*1000., data.len(), start.elapsed().as_secs_f64()*1000.);
        self.preview_active = true;
        Ok(encoded)
    }

    /// Éteint explicitement le mode "Canon EOS Viewfinder" (live view) côté
    /// boîtier. Sans cela, la caméra reste bloquée en mode aperçu (écran noir,
    /// réglages qui ne réaffichent plus) quand on arrête simplement de lire
    /// des frames côté logiciel, jusqu'à une déconnexion/reconnexion.
    fn stop_live_view(&mut self) -> Result<(), String> {
        if !self.preview_active { return Ok(()); }
        let camera = self.camera()?;
        // Some EOS 2000D sessions report busy while changing the viewfinder.
        // Retry only the viewfinder setting, never the shutter release.
        for attempt in 0..3 {
            let widget = match camera.config_key::<ToggleWidget>("viewfinder").wait() {
                Ok(widget) => widget,
                // No viewfinder widget on this body: nothing to stop,
                // matching the previous silent behaviour.
                Err(_) => {
                    self.preview_active = false;
                    return Ok(());
                }
            };
            widget.set_toggled(false);
            let result = camera.set_config(&widget).wait();
            match result {
                Ok(()) => {
                    self.preview_active = false;
                    return Ok(());
                }
                Err(e) => {
                    let message = e.to_string();
                    let busy = message.contains("I/O in progress") || message.contains("Device Busy");
                    if !busy || attempt == 2 {
                        log::warn!("stop viewfinder failed attempt={} error={e}", attempt + 1);
                        return Err(format!("Arrêt Live View impossible: {e}"));
                    }
                    log::warn!("viewfinder busy, retry attempt={}", attempt + 1);
                    thread::sleep(Duration::from_millis(200 * (attempt + 1)));
                }
            }
        }
        unreachable!()
    }

    /// Déclenche une mise au point automatique avant la capture. Certains
    /// boîtiers Canon EOS (dont le 450D) ne le font pas automatiquement lors
    /// d'un déclenchement piloté par USB. Si le réglage n'existe pas sur le
    /// modèle connecté, on l'ignore silencieusement.
    fn set_autofocus(&self, camera: &Camera, active: bool) -> Result<(), String> {
        let widget = camera.config_key::<ToggleWidget>("autofocusdrive").wait()
            .map_err(|e| format!("Autofocus indisponible: {e}"))?;
        widget.set_toggled(active);
        camera.set_config(&widget).wait()
            .map_err(|e| format!("Commande autofocus refusée: {e}"))?;
        log::info!("autofocus command active={active}");
        Ok(())
    }

    fn autofocus(&self, camera: &Camera) -> Result<(), String> {
        let start = Instant::now();
        log::info!("autofocus requested");
        let widget = camera.config_key::<ToggleWidget>("autofocusdrive").wait()
            .map_err(|e| format!("Autofocus indisponible: {e}"))?;
        widget.set_toggled(true);
        camera.set_config(&widget).wait()
            .map_err(|e| format!("Autofocus refusé: {e}"))?;
        // Capture and sequence operations use a bounded hold. Interactive
        // focus uses separate start and stop requests.
        thread::sleep(Duration::from_millis(1500));
        widget.set_toggled(false);
        camera.set_config(&widget).wait()
            .map_err(|e| format!("Libération autofocus impossible: {e}"))?;
        log::info!("autofocus released duration_ms={}", start.elapsed().as_millis());
        Ok(())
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
        let start = Instant::now();
        log::info!("download start");
        camera
            .fs()
            .download_to(folder.as_ref(), name.as_ref(), &local_path)
            .wait()
            .map_err(|e| format!("Téléchargement impossible: {e}"))?;
        let size = std::fs::metadata(&local_path).map_err(|e| format!("Fichier inaccessible: {e}"))?.len();
        if size == 0 { return Err("Fichier téléchargé vide".into()); }
        if matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg") {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = std::fs::File::open(&local_path).map_err(|e| format!("Lecture du fichier impossible: {e}"))?;
            let mut marker = [0u8; 2];
            file.read_exact(&mut marker).map_err(|e| format!("JPEG incomplet: {e}"))?;
            if marker != [0xff, 0xd8] { return Err("En-tête JPEG invalide".into()); }
            file.seek(SeekFrom::End(-2)).map_err(|e| format!("JPEG incomplet: {e}"))?;
            file.read_exact(&mut marker).map_err(|e| format!("JPEG incomplet: {e}"))?;
            if marker != [0xff, 0xd9] { return Err("Fin JPEG manquante".into()); }
        }
        log::info!("download saved bytes={size} duration_ms={}", start.elapsed().as_millis());
        Ok(local_path.to_string_lossy().to_string())
    }

    /// Capture une image, la télécharge dans `save_dir` et renvoie le chemin
    /// local. Si `bulb_secs` est fourni, effectue une pose bulb (ouverture
    /// manuelle de l'obturateur pendant la durée indiquée) plutôt qu'une
    /// capture normale.
    fn capture_and_download(
        &mut self,
        save_dir: &str,
        file_stem: &str,
        bulb_secs: Option<u64>,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        if let Some(secs) = bulb_secs {
            return self.capture_bulb_and_download(save_dir, file_stem, secs, stop);
        }
        let camera = self.camera()?;
        // Preserve best-effort autofocus for existing capture behavior, with diagnostics.
        if let Err(e) = self.autofocus(camera) {
            log::warn!("pre-capture autofocus unavailable: {e}");
        }
        let capture_start = Instant::now();
        log::info!("capture_image start");
        let camera_path = camera
            .capture_image()
            .wait()
            .map_err(|e| format!("Échec du déclenchement: {e}. Vérifiez qu'une carte mémoire est insérée et que la mise au point est possible (éclairage, capuchon retiré)."))?;
        log::info!("capture_image received duration_ms={}", capture_start.elapsed().as_millis());
        self.download_camera_path(camera, &camera_path, save_dir, file_stem)
    }

    /// Force la cible de capture « Internal RAM »: l'image ne touche jamais
    /// la carte (le boîtier fonctionne même sans carte — utile ici, le 450D
    /// refuse les cartes SDXC) et arrive sur l'ordinateur via l'événement
    /// PTP FILE_ADDED.
    fn ensure_capture_target_ram(&self, camera: &Camera) -> Result<(), String> {
        let widget = match camera.config_key::<RadioWidget>("capturetarget").wait() {
            Ok(w) => w,
            Err(_) => return Ok(()),
        };
        // Volontairement PAS de raccourci quand la cible est déjà la RAM:
        // c'est l'écriture elle-même qui déclenche la préparation du mode
        // capture côté libgphoto2 (camera_prepare_capture, appelé par les
        // chemins set_config uniquement) — l'armement sans lequel le
        // BulbStart suivant est ignoré en silence après une mise sous
        // tension.
        let ram_choice = widget
            .choices_iter()
            .find(|c| c.to_lowercase().contains("ram"))
            .ok_or_else(|| {
                "Aucune cible « RAM interne » disponible pour la capture bulb".to_string()
            })?;
        widget
            .set_choice(&ram_choice)
            .and_then(|_| camera.set_config(&widget).wait().map_err(Into::into))
            .map_err(|e| format!("Impossible de cibler la RAM interne (capturetarget): {e}"))?;
        Ok(())
    }

    /// Pose bulb, entièrement dans la session gphoto2 interne (une seule
    /// session PTP du début à la fin — le boîtier de 2008 tolère très mal
    /// les ouvertures/fermetures de session autour d'une exposition):
    /// cible RAM interne, ouverture de l'obturateur, drainage des événements
    /// pendant la durée demandée, fermeture, puis téléchargement dès
    /// l'événement FILE_ADDED. L'autofocus n'est pas déclenché (poses bulb =
    /// expositions longues, typiquement en faible lumière où l'AF
    /// automatique est peu fiable).
    ///
    /// Le drapeau `stop` écourte la pose: l'obturateur est refermé
    /// immédiatement et l'image, exposée plus court que prévu, est
    /// téléchargée normalement — la session survit à l'annulation.
    ///
    /// wait_event exige le pilote ptp2 patché (chargé via CAMLIBS, cf.
    /// packaging/libgphoto2-*.patch): la version 2.5.34 d'origine plante en
    /// natif dans le traitement des changements de propriété
    /// (_get_Canon_EOS_ImageFormat lit une structure non initialisée,
    /// camlibs/ptp2/config.c:2916).
    fn capture_bulb_and_download(
        &mut self,
        save_dir: &str,
        file_stem: &str,
        bulb_secs: u64,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        // Borne la durée: une valeur aberrante (faute de frappe, appel forgé)
        // garderait l'obturateur ouvert pendant des heures. 2h couvre
        // largement les usages réels (astrophotographie comprise).
        const MAX_BULB_SECS: u64 = 7200;
        if bulb_secs == 0 || bulb_secs > MAX_BULB_SECS {
            return Err(format!(
                "Durée bulb invalide: {bulb_secs}s (doit être entre 1 et {MAX_BULB_SECS}s)"
            ));
        }
        match self.bulb_exposure_once(save_dir, file_stem, bulb_secs, stop) {
            // Refus silencieux du BulbStart (boîtier en cours
            // d'initialisation après mise sous tension, ou digestion d'une
            // session précédente): une session PTP neuve le débloque —
            // vérifié sur boîtier, c'est ainsi qu'une invocation CLI
            // fraîche réussit là où la session en cours échoue. Un seul
            // essai supplémentaire: répéter des cycles ouverture/fermeture
            // à vide verrouille le boîtier jusqu'au redémarrage physique
            // (également vérifié).
            Err(e) if e == BULB_NOT_STARTED => {
                self.camera = None;
                thread::sleep(Duration::from_secs(2));
                self.connect()?;
                self.bulb_exposure_once(save_dir, file_stem, bulb_secs, stop)
            }
            other => other,
        }
    }

    /// Une tentative de pose bulb dans la session courante. Retourne
    /// [`BULB_NOT_STARTED`] si le boîtier a ignoré silencieusement
    /// l'ouverture (aucun écho d'exposition).
    fn bulb_exposure_once(
        &self,
        save_dir: &str,
        file_stem: &str,
        bulb_secs: u64,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        let camera = self.camera()?;
        self.ensure_capture_target_ram(camera)?;

        // Draine la file d'événements initiale avant d'ouvrir l'obturateur:
        // à la première capture après mise sous tension, le boîtier finit
        // d'initialiser son mode capture (il émet un dump complet de ses
        // propriétés) et ignore silencieusement un BulbStart envoyé pendant
        // cette phase — le premier bulb échouait sans erreur, obturateur
        // jamais ouvert. On lit les événements jusqu'à un timeout (file
        // vide = boîtier prêt); sur un boîtier déjà initialisé, le premier
        // wait_event expire immédiatement et ne coûte rien.
        let sync_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < sync_deadline {
            if let Ok(gphoto2::camera::CameraEvent::Timeout) =
                camera.wait_event(Duration::from_millis(400)).wait()
            {
                break;
            }
        }

        // Ouverture vérifiée: un BulbStart peut être accepté (retour OK)
        // mais silencieusement ignoré si le boîtier n'est pas prêt —
        // constaté à la première pose après mise sous tension et juste
        // après la fermeture d'une session précédente. L'obturateur
        // réellement ouvert s'annonce par un événement (« Camera Status »
        // puis « BulbExposureTime » chaque seconde): 5s sans aucun écho =
        // obturateur resté fermé. Dans ce cas on n'envoie PAS de bulbend:
        // il n'y a rien à refermer, et les bulbend sur obturateur fermé
        // font entrer le boîtier dans un état de refus persistant que seul
        // un redémarrage physique lève (constaté à répétition).
        let mut early_file: Option<gphoto2::file::CameraFilePath> = None;
        let mut opened = false;
        let bulb = camera
            .config_key::<ToggleWidget>("bulb")
            .wait()
            .map_err(|e| format!("Mode bulb indisponible sur cet appareil: {e}"))?;
        bulb.set_toggled(true);
        camera
            .set_config(&bulb)
            .wait()
            .map_err(|e| format!("Impossible d'ouvrir l'obturateur (bulb): {e}"))?;
        let started = Instant::now();
        let probe_deadline = started + Duration::from_secs(5);
        while Instant::now() < probe_deadline {
            match camera.wait_event(Duration::from_millis(500)).wait() {
                Ok(gphoto2::camera::CameraEvent::Unknown(s))
                    if s.contains("BulbExposureTime") || s.contains("Camera Status") =>
                {
                    opened = true;
                    break;
                }
                Ok(gphoto2::camera::CameraEvent::NewFile(path)) => {
                    // Exposition déjà terminée (vitesse effective
                    // non-bulb): image à récupérer, rien à refermer.
                    early_file = Some(path);
                    opened = true;
                    break;
                }
                _ => {}
            }
        }
        if !opened && early_file.is_none() {
            return Err(BULB_NOT_STARTED.to_string());
        }

        // Pendant la pose, on draine les événements (le boîtier en émet en
        // continu, p.ex. BulbExposureTime chaque seconde): wait_event sert
        // de sommeil, par tranches courtes pour vérifier le drapeau
        // d'annulation. Les erreurs sont tolérées, refermer l'obturateur à
        // l'heure prime. Un FILE_ADDED précoce est conservé: si le boîtier
        // termine l'exposition de lui-même (molette hors bulb, vitesse
        // effective non-bulb), l'image arrive pendant cette boucle et la
        // jeter la perdrait définitivement.
        let exposure_end = started + Duration::from_secs(bulb_secs);
        while Instant::now() < exposure_end && !stop.load(Ordering::SeqCst) {
            let remaining = exposure_end - Instant::now();
            let slice = remaining.min(Duration::from_millis(500));
            if let Ok(gphoto2::camera::CameraEvent::NewFile(path)) =
                camera.wait_event(slice).wait()
            {
                early_file = Some(path);
                break;
            }
        }

        // Fermeture de l'obturateur: critique — le laisser ouvert expose le
        // capteur indéfiniment et vide la batterie. Une erreur PTP
        // transitoire (fréquente sur ce boîtier juste après une pose) ne
        // doit pas faire abandonner: plusieurs tentatives espacées.
        let mut close_err = String::new();
        for attempt in 0..3 {
            if attempt > 0 {
                thread::sleep(Duration::from_secs(1));
            }
            let result = camera
                .config_key::<ToggleWidget>("bulb")
                .wait()
                .and_then(|w| {
                    w.set_toggled(false);
                    camera.set_config(&w).wait()
                });
            match result {
                Ok(()) => {
                    close_err.clear();
                    break;
                }
                Err(e) => close_err = e.to_string(),
            }
        }
        if !close_err.is_empty() {
            return Err(format!(
                "Impossible de refermer l'obturateur (bulb): {close_err}. \
                 Éteignez puis rallumez le boîtier si l'obturateur reste ouvert."
            ));
        }

        if let Some(path) = early_file {
            let result = self.download_camera_path(camera, &path, save_dir, file_stem);
            self.wait_camera_ready();
            return result;
        }

        // Draine jusqu'à FILE_ADDED, qui donne le chemin de l'image en RAM.
        // Le délai est calé sur la durée d'exposition réelle (pas la durée
        // demandée: une pose de 2h annulée à 10s ne doit pas bloquer le
        // thread caméra 2h), plus une marge couvrant la réduction de bruit
        // « pose longue » de Canon, qui traite l'image après la fermeture de
        // l'obturateur pendant une durée pouvant approcher celle de la pose.
        let deadline = Instant::now() + started.elapsed() + Duration::from_secs(60);
        let mut last_err = String::new();
        while Instant::now() < deadline {
            match camera.wait_event(Duration::from_secs(2)).wait() {
                Ok(gphoto2::camera::CameraEvent::NewFile(path)) => {
                    let result = self.download_camera_path(camera, &path, save_dir, file_stem);
                    // Le boîtier reste occupé quelques secondes après une
                    // pose (traitement interne); sans cette attente, le
                    // déclenchement suivant d'une séquence échouerait avec
                    // « Unspecified error ».
                    self.wait_camera_ready();
                    return result;
                }
                Ok(_) => {}
                Err(e) => {
                    last_err = e.to_string();
                    thread::sleep(Duration::from_millis(300));
                }
            }
        }
        let detail = if last_err.is_empty() {
            String::new()
        } else {
            format!(" (dernière erreur: {last_err})")
        };
        Err(format!(
            "Aucun fichier détecté après l'exposition bulb (délai dépassé){detail}"
        ))
    }

    /// Attend (au plus 20s) que le boîtier réponde à nouveau à une lecture
    /// de réglage anodine. Sans appareil connecté, retourne immédiatement.
    fn wait_camera_ready(&self) {
        let Ok(camera) = self.camera() else { return };
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if camera
                .config_key::<RadioWidget>("shutterspeed")
                .wait()
                .is_ok()
            {
                return;
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    fn capture_single(
        &mut self,
        save_dir: &str,
        bulb_secs: Option<u64>,
        stop: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        std::fs::create_dir_all(save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        if let Err(e) = self.stop_live_view() {
            // Let capture_image perform its own transition if the driver cannot
            // disable the viewfinder. The shutter is submitted only once.
            log::warn!("capture continuing after viewfinder stop failure: {e}");
        }
        let stem = format!("capture_{}", timestamp());
        let result = self.capture_and_download(save_dir, &stem, bulb_secs, stop);
        if let Err(ref e) = result { log::error!("capture failed: {e}"); }
        result
    }

    fn apply_shot_config(&self, shot: &ShotConfigLike) -> Result<(), String> {
        if let Some(v) = &shot.iso {
            self.set_config("iso", v)?;
        }
        if let Some(v) = &shot.shutterspeed {
            self.set_config("shutterspeed", v)?;
        }
        if let Some(v) = &shot.aperture {
            self.set_config("aperture", v)?;
        }
        Ok(())
    }

    fn run_sequence(
        &mut self,
        shots: Vec<ShotConfig>,
        save_dir: &str,
        app: &AppHandle,
        stop: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        // Vitesse effective au fil des plans (un plan « (inchangé) » hérite
        // de celle du plan précédent, ou du réglage courant du boîtier au
        // départ): permet de refuser clairement un plan en bulb sans durée,
        // qui partirait sinon dans la capture normale et échouerait avec un
        // « Unspecified error » cryptique.
        let mut effective_shutter = self
            .read_config_choice(self.camera()?, "shutterspeed")
            .map(|c| c.current)
            .unwrap_or_default();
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
            if let Some(s) = &shot.shutterspeed {
                effective_shutter = s.clone();
            }
            if effective_shutter == "bulb" && shot.bulb_secs.is_none() {
                let e = format!(
                    "Plan {}: vitesse « bulb » sans durée — renseignez la colonne Bulb (s) ou choisissez une autre vitesse",
                    index + 1
                );
                emit_progress(app, index, total, &label, None, false, Some(e.clone()));
                return Err(e);
            }
            if let Err(e) = self.apply_shot_config(&ShotConfigLike {
                iso: shot.iso.clone(),
                shutterspeed: shot.shutterspeed.clone(),
                aperture: shot.aperture.clone(),
            }) {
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
        &mut self,
        params: &IntervalometerParams,
        app: &AppHandle,
        stop: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(&params.save_dir).map_err(|e| format!("Dossier invalide: {e}"))?;
        self.camera()?;
        self.apply_shot_config(&ShotConfigLike {
            iso: params.iso.clone(),
            shutterspeed: params.shutterspeed.clone(),
            aperture: params.aperture.clone(),
        })?;
        // Même garde-fou que pour les séquences: en vitesse bulb (choisie
        // ici ou héritée du réglage courant du boîtier), une durée est
        // indispensable. La lecture PTP (coûteuse) n'a lieu que si la
        // vitesse n'a pas été fournie explicitement.
        if params.bulb_secs.is_none() {
            let current = match &params.shutterspeed {
                Some(s) => s.clone(),
                None => self
                    .read_config_choice(self.camera()?, "shutterspeed")
                    .map(|c| c.current)
                    .unwrap_or_default(),
            };
            if current == "bulb" {
                return Err(
                    "Vitesse « bulb » sans durée — renseignez la durée bulb ou choisissez une autre vitesse"
                        .to_string(),
                );
            }
        }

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

/// Dossier contenant le pilote libgphoto2 `ptp2.so` patché (correctif du
/// plantage natif décrit dans capture_bulb_and_download, voir
/// packaging/libgphoto2-*.patch). Cherché dans l'ordre: variable
/// d'environnement dédiée, emplacement du paquet installé, puis dossier
/// `camlibs/` du dépôt (mode développement, cwd = src-tauri). S'il est
/// introuvable, gphoto2 utilise le pilote système — fonctionnel mais exposé
/// au plantage aléatoire.
pub fn patched_camlibs_dir() -> Option<String> {
    if let Ok(dir) = std::env::var("CANON_REMOTE_CAMLIBS") {
        if Path::new(&dir).join("ptp2.so").exists() {
            return Some(dir);
        }
    }
    for dir in ["/usr/lib/canon-remote/camlibs", "camlibs"] {
        if Path::new(dir).join("ptp2.so").exists() {
            // Chemin absolu: le sous-processus peut avoir un autre cwd.
            if let Ok(abs) = std::fs::canonicalize(dir) {
                return Some(abs.to_string_lossy().to_string());
            }
        }
    }
    None
}

/// Réinitialisation USB du boîtier Canon (équivalent logiciel d'un
/// débranchement/rebranchement): localise dans sysfs les périphériques
/// Canon (idVendor 04a9) exposant une interface « Still Imaging » (classe
/// USB 06, le transport PTP des appareils photo — pour ne jamais toucher
/// une imprimante ou un scanner Canon) et envoie l'ioctl USBDEVFS_RESET
/// sur leur nœud /dev/bus/usb. Spécifique Linux, comme le reste du projet.
pub(crate) fn usb_reset_canon() -> bool {
    const USBDEVFS_RESET: libc::c_ulong = 0x5514;
    let Ok(entries) = std::fs::read_dir("/sys/bus/usb/devices") else {
        return false;
    };
    for entry in entries.flatten() {
        let dev_path = entry.path();
        let vendor = match std::fs::read_to_string(dev_path.join("idVendor")) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if vendor.trim() != "04a9" || !has_still_imaging_interface(&dev_path) {
            continue;
        }
        let bus: u32 = match std::fs::read_to_string(dev_path.join("busnum"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            Some(n) => n,
            None => continue,
        };
        let dev: u32 = match std::fs::read_to_string(dev_path.join("devnum"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            Some(n) => n,
            None => continue,
        };
        let node = match std::ffi::CString::new(format!("/dev/bus/usb/{bus:03}/{dev:03}")) {
            Ok(c) => c,
            Err(_) => continue,
        };
        unsafe {
            let fd = libc::open(node.as_ptr(), libc::O_WRONLY);
            if fd < 0 {
                // Périphérique inaccessible (droits, débranché entre-temps):
                // essayer les autres candidats plutôt qu'abandonner.
                continue;
            }
            let ok = libc::ioctl(fd, USBDEVFS_RESET, 0) == 0;
            libc::close(fd);
            if ok {
                return true;
            }
        }
    }
    false
}

/// Vrai si le périphérique sysfs expose au moins une interface de classe
/// USB 06 (« Still Imaging », le transport PTP des appareils photo).
fn has_still_imaging_interface(dev_path: &Path) -> bool {
    let Ok(children) = std::fs::read_dir(dev_path) else {
        return false;
    };
    children.flatten().any(|iface| {
        std::fs::read_to_string(iface.path().join("bInterfaceClass"))
            .map(|c| c.trim() == "06")
            .unwrap_or(false)
    })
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
